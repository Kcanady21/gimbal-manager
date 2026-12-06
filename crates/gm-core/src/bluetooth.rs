// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Bluetooth (gimbal-manager-prompts/M5-bluetooth.md): BlueZ's
//! state in plain words, and its rules. No D-Bus here: gm-system reads it
//! from BlueZ and keeps no Bluetooth state of its own (D17: BlueZ keeps the
//! paired devices, their names, trust and blocks, and Noctalia shows the
//! same).

/// A Bluetooth adapter (BlueZ's `Adapter1`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Adapter {
    /// BlueZ's object path (`/org/bluez/hci0`).
    pub path: String,
    pub address: String,
    /// The name other devices see (BlueZ's Alias).
    pub name: String,
    pub powered: bool,
    pub discoverable: bool,
}

/// A device BlueZ knows: paired, or seen nearby (BlueZ's `Device1`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Device {
    pub path: String,
    /// The adapter's path.
    pub adapter: String,
    pub address: String,
    /// The device's own name, if it gave one.
    pub name: Option<String>,
    /// The name shown (BlueZ's Alias: the user's name for it, or else the
    /// device's own name, or else its address).
    pub alias: String,
    /// BlueZ's icon name ("audio-headset", "input-mouse").
    pub icon: String,
    /// The Class of Device, when known.
    pub class: u32,
    pub paired: bool,
    pub connected: bool,
    /// Connects on its own when it's on and nearby.
    pub trusted: bool,
    pub blocked: bool,
    /// Percent, if the device reports it (BlueZ's `Battery1`).
    pub battery: Option<u8>,
    /// Its services' UUIDs.
    pub uuids: Vec<String>,
    /// Signal strength while scanning.
    pub rssi: Option<i16>,
}

/// The radio switch (rfkill) for Bluetooth.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Radio {
    /// Off by software: airplane mode or a key; the user may clear it.
    pub soft_blocked: bool,
    /// Off by a hardware switch.
    pub hard_blocked: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct State {
    pub adapters: Vec<Adapter>,
    pub devices: Vec<Device>,
    pub radio: Radio,
}

impl State {
    /// The adapter in use: the only one, or the first (BlueZ's own default
    /// is the lowest hciN).
    pub fn adapter(&self) -> Option<&Adapter> {
        self.adapters.iter().min_by(|a, b| a.path.cmp(&b.path))
    }

    pub fn adapter_by(&self, path: &str) -> Option<&Adapter> {
        self.adapters.iter().find(|a| a.path == path)
    }

    pub fn device(&self, path: &str) -> Option<&Device> {
        self.devices.iter().find(|d| d.path == path)
    }

    /// "My devices": the adapter's paired devices, connected first, then
    /// by name.
    pub fn paired(&self, adapter: &str) -> Vec<&Device> {
        let mut v: Vec<&Device> = self
            .devices
            .iter()
            .filter(|d| d.adapter == adapter && d.paired)
            .collect();
        v.sort_by(|a, b| {
            b.connected
                .cmp(&a.connected)
                .then_with(|| a.alias.to_lowercase().cmp(&b.alias.to_lowercase()))
                .then_with(|| a.address.cmp(&b.address))
        });
        v
    }

    /// "Add a device": the devices nearby that aren't paired, strongest
    /// signal first. Without names: only when asked (`all`).
    pub fn nearby(&self, adapter: &str, all: bool) -> Vec<&Device> {
        let mut v: Vec<&Device> = self
            .devices
            .iter()
            .filter(|d| d.adapter == adapter && !d.paired && (all || has_name(d)))
            .collect();
        v.sort_by(|a, b| {
            b.rssi
                .unwrap_or(i16::MIN)
                .cmp(&a.rssi.unwrap_or(i16::MIN))
                .then_with(|| a.alias.to_lowercase().cmp(&b.alias.to_lowercase()))
                .then_with(|| a.address.cmp(&b.address))
        });
        v
    }
}

/// Whether the device gave a name (BlueZ shows the address as the Alias
/// of one that didn't).
pub fn has_name(d: &Device) -> bool {
    d.name.as_deref().is_some_and(|n| !n.trim().is_empty())
        || (!d.alias.is_empty() && d.alias.replace('-', ":") != d.address)
}

/// What kind of device it is, from BlueZ's icon and the Class of Device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Headphones,
    Headset,
    Speaker,
    Mouse,
    Keyboard,
    GameController,
    Phone,
    Computer,
    Tablet,
    Watch,
    Tv,
    Printer,
    Camera,
    Other,
}

impl Kind {
    /// The type in words (BT6).
    pub fn words(self) -> &'static str {
        match self {
            Kind::Headphones => "Headphones",
            Kind::Headset => "Headset",
            Kind::Speaker => "Speaker",
            Kind::Mouse => "Mouse",
            Kind::Keyboard => "Keyboard",
            Kind::GameController => "Game controller",
            Kind::Phone => "Phone",
            Kind::Computer => "Computer",
            Kind::Tablet => "Tablet",
            Kind::Watch => "Watch",
            Kind::Tv => "TV",
            Kind::Printer => "Printer",
            Kind::Camera => "Camera",
            Kind::Other => "Bluetooth device",
        }
    }

    /// A symbolic icon in the Adwaita icon theme.
    pub fn icon(self) -> &'static str {
        match self {
            Kind::Headphones => "audio-headphones-symbolic",
            Kind::Headset => "audio-headset-symbolic",
            Kind::Speaker => "audio-speakers-symbolic",
            Kind::Mouse => "input-mouse-symbolic",
            Kind::Keyboard => "input-keyboard-symbolic",
            Kind::GameController => "input-gaming-symbolic",
            Kind::Phone => "phone-symbolic",
            Kind::Computer => "computer-symbolic",
            Kind::Tablet => "input-tablet-symbolic",
            Kind::Watch => "preferences-system-time-symbolic",
            Kind::Tv => "video-display-symbolic",
            Kind::Printer => "printer-symbolic",
            Kind::Camera => "camera-photo-symbolic",
            Kind::Other => "bluetooth-symbolic",
        }
    }
}

/// The kind from BlueZ's icon name first (it reads the class and the
/// appearance itself), then the Class of Device.
pub fn kind(d: &Device) -> Kind {
    match d.icon.as_str() {
        "audio-headphones" => return Kind::Headphones,
        "audio-headset" => return Kind::Headset,
        "audio-card" | "audio-speakers" => return Kind::Speaker,
        "input-mouse" => return Kind::Mouse,
        "input-keyboard" => return Kind::Keyboard,
        "input-gaming" => return Kind::GameController,
        "input-tablet" => return Kind::Tablet,
        "phone" => return Kind::Phone,
        "computer" => return Kind::Computer,
        "video-display" => return Kind::Tv,
        "printer" => return Kind::Printer,
        "camera-photo" | "camera-video" => return Kind::Camera,
        _ => {}
    }
    // The Class of Device: major class in bits 8-12, minor in 2-7.
    let major = (d.class >> 8) & 0x1f;
    let minor = (d.class >> 2) & 0x3f;
    match major {
        0x01 => Kind::Computer,
        0x02 => Kind::Phone,
        0x04 => match minor {
            0x01 | 0x02 => Kind::Headset,
            0x06 => Kind::Headphones,
            0x05 | 0x07 | 0x0a | 0x0b => Kind::Speaker,
            0x0f | 0x10 => Kind::Tv,
            _ => Kind::Speaker,
        },
        0x05 => match minor & 0x30 {
            0x10 => Kind::Keyboard,
            0x20 => Kind::Mouse,
            _ if minor & 0x0f == 0x01 || minor & 0x0f == 0x02 => Kind::GameController,
            _ => Kind::Keyboard,
        },
        0x06 => Kind::Printer,
        0x07 => Kind::Watch,
        _ => Kind::Other,
    }
}

/// A service's 16-bit UUID in BlueZ's 128-bit form.
fn short(uuid: &str) -> Option<u16> {
    let u = uuid.to_ascii_lowercase();
    let rest = u.strip_suffix("-0000-1000-8000-00805f9b34fb")?;
    u16::from_str_radix(rest.strip_prefix("0000")?, 16).ok()
}

/// What the device does, in words (BT6's details), from its services.
pub fn services(uuids: &[String]) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    for u in uuids.iter().filter_map(|u| short(u)) {
        let w = match u {
            0x110a | 0x110b | 0x110d => "Music",
            0x1108 | 0x1112 | 0x111e | 0x111f => "Calls",
            0x110c | 0x110e | 0x110f => "Media controls",
            0x1124 | 0x1812 => "Keyboard, mouse or controller",
            0x1105 | 0x1106 => "File transfer",
            0x1115..=0x1117 => "Internet sharing",
            0x112f => "Phone book",
            0x1132..=0x1134 => "Messages",
            0x180f => "Battery level",
            _ => continue,
        };
        if !out.contains(&w) {
            out.push(w);
        }
    }
    out
}

/// A device that plays or records sound: its mode is on the Sound page.
pub fn is_audio(d: &Device) -> bool {
    matches!(kind(d), Kind::Headphones | Kind::Headset | Kind::Speaker)
        || d.uuids
            .iter()
            .filter_map(|u| short(u))
            .any(|u| matches!(u, 0x110b | 0x110d | 0x1108 | 0x111e))
}

/// The row's subtitle in "My devices": its state, and the battery if
/// known.
pub fn status(d: &Device) -> String {
    let state = if d.blocked {
        "Blocked"
    } else if d.connected {
        "Connected"
    } else {
        "Not connected"
    };
    match d.battery {
        Some(b) if !d.blocked => format!("{state} · Battery {b} %"),
        _ => state.to_string(),
    }
}

/// What BlueZ asks the pairing agent (`Agent1`'s methods).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    /// RequestPinCode: an older device; the user types its PIN.
    PinCode,
    /// RequestPasskey: the device shows a code; the user types it here.
    Passkey,
    /// DisplayPinCode: the user types this PIN on the device.
    DisplayPinCode(String),
    /// DisplayPasskey: the user types this code on the device (a keyboard).
    DisplayPasskey(u32),
    /// RequestConfirmation: both show this code; does it match?
    Confirm(u32),
    /// RequestAuthorization: the device wants to pair with this computer.
    Authorize,
    /// AuthorizeService: the device wants to use a service.
    AuthorizeService(String),
}

/// The user's answer to a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Pin(String),
    Passkey(u32),
    Yes,
    No,
}

impl Request {
    /// Whether BlueZ waits for an answer (the display methods only show).
    pub fn waits(&self) -> bool {
        !matches!(
            self,
            Request::DisplayPinCode(_) | Request::DisplayPasskey(_)
        )
    }
}

/// A request in plain words: a heading and the question (BT5).
pub fn prompt(req: &Request, name: &str, kind: Kind) -> (String, String) {
    match req {
        Request::PinCode => (
            format!("Pair with {name}"),
            format!(
                "Type the PIN for {name}. It's in its manual or on the device; many use 0000 or 1234."
            ),
        ),
        Request::Passkey => (
            format!("Pair with {name}"),
            format!("Type the code {name} shows."),
        ),
        Request::DisplayPinCode(pin) => (format!("Pair with {name}"), typing(name, kind, pin)),
        Request::DisplayPasskey(key) => (
            format!("Pair with {name}"),
            typing(name, kind, &format!("{key:06}")),
        ),
        Request::Confirm(key) => (
            format!("Pair with {name}?"),
            format!("Does {name} show {key:06}?"),
        ),
        Request::Authorize => (
            format!("Pair with {name}?"),
            format!("{name} wants to pair with this computer."),
        ),
        Request::AuthorizeService(uuid) => {
            let what = services(std::slice::from_ref(uuid))
                .first()
                .map(|w| w.to_lowercase())
                .unwrap_or_else(|| "a service".to_string());
            (
                format!("Allow {name}?"),
                format!("{name} wants to use {what} on this computer."),
            )
        }
    }
}

fn typing(name: &str, kind: Kind, code: &str) -> String {
    if kind == Kind::Keyboard {
        format!("Type {code} on {name}, then press Enter.")
    } else {
        format!("Enter {code} on {name}.")
    }
}

/// A BlueZ error in plain words, by its D-Bus name.
pub fn error_words(name: &str) -> &'static str {
    match name.rsplit('.').next().unwrap_or("") {
        "AuthenticationCanceled" => "Pairing was cancelled.",
        "AuthenticationRejected" => "Pairing was turned down.",
        "AuthenticationFailed" => "The codes didn't match, or the device turned it down.",
        "AuthenticationTimeout" => "The device didn't answer in time.",
        "ConnectionAttemptFailed" | "PageTimeout" => {
            "The device didn't answer. Check it's on and nearby."
        }
        "AlreadyExists" => "It's already paired.",
        "AlreadyConnected" => "It's already connected.",
        "InProgress" => "It's already being paired or connected.",
        "NotReady" => "Bluetooth isn't ready yet.",
        "Blocked" => "Bluetooth is turned off by the radio switch.",
        "DoesNotExist" | "UnknownObject" => "That device isn't there any more.",
        "NotAvailable" | "NotSupported" | "ProfileUnavailable" => {
            "The device doesn't offer anything this computer can use."
        }
        _ => "Bluetooth didn't take the change.",
    }
}

/// A PIN as typed: 1–16 characters.
pub fn pin_ok(pin: &str) -> bool {
    let n = pin.chars().count();
    (1..=16).contains(&n)
}

/// A passkey as typed: up to six digits.
pub fn passkey(text: &str) -> Option<u32> {
    let t = text.trim();
    if t.is_empty() || t.len() > 6 || !t.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    t.parse().ok()
}

/// A stand-in state for the tests of gm-core, gm-system and the page: one
/// adapter, a connected headset with its battery, a paired mouse, and two
/// devices nearby (a keyboard, and one without a name).
#[doc(hidden)]
pub mod testing {
    use super::*;

    pub const ADAPTER: &str = "/org/bluez/hci0";
    pub const HEADSET: &str = "/org/bluez/hci0/dev_88_D0_39_B5_4A_DE";
    pub const MOUSE: &str = "/org/bluez/hci0/dev_11_22_33_44_55_66";
    pub const KEYBOARD: &str = "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_01";
    pub const NAMELESS: &str = "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_02";

    fn uuid(short: u16) -> String {
        format!("0000{short:04x}-0000-1000-8000-00805f9b34fb")
    }

    pub fn state() -> State {
        State {
            adapters: vec![Adapter {
                path: ADAPTER.into(),
                address: "28:0C:50:6B:81:76".into(),
                name: "kyle-framework".into(),
                powered: true,
                discoverable: false,
            }],
            devices: vec![
                Device {
                    path: MOUSE.into(),
                    adapter: ADAPTER.into(),
                    address: "11:22:33:44:55:66".into(),
                    name: Some("MX Anywhere 3".into()),
                    alias: "MX Anywhere 3".into(),
                    icon: "input-mouse".into(),
                    paired: true,
                    trusted: true,
                    uuids: vec![uuid(0x1124)],
                    ..Device::default()
                },
                Device {
                    path: HEADSET.into(),
                    adapter: ADAPTER.into(),
                    address: "88:D0:39:B5:4A:DE".into(),
                    name: Some("Soundcore Flare 2".into()),
                    alias: "Soundcore Flare 2".into(),
                    icon: "audio-headset".into(),
                    class: 0x240404,
                    paired: true,
                    connected: true,
                    trusted: true,
                    battery: Some(80),
                    uuids: vec![uuid(0x110b), uuid(0x111e), uuid(0x110e)],
                    ..Device::default()
                },
                Device {
                    path: KEYBOARD.into(),
                    adapter: ADAPTER.into(),
                    address: "AA:BB:CC:DD:EE:01".into(),
                    name: Some("K380".into()),
                    alias: "K380".into(),
                    icon: "input-keyboard".into(),
                    rssi: Some(-50),
                    ..Device::default()
                },
                Device {
                    path: NAMELESS.into(),
                    adapter: ADAPTER.into(),
                    address: "AA:BB:CC:DD:EE:02".into(),
                    alias: "AA-BB-CC-DD-EE-02".into(),
                    rssi: Some(-40),
                    ..Device::default()
                },
            ],
            radio: Radio::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::*;
    use super::*;

    #[test]
    fn my_devices_connected_first_and_nearby_by_signal() {
        let st = state();
        let mine: Vec<&str> = st
            .paired(ADAPTER)
            .iter()
            .map(|d| d.alias.as_str())
            .collect();
        assert_eq!(mine, vec!["Soundcore Flare 2", "MX Anywhere 3"]);
        let near: Vec<&str> = st
            .nearby(ADAPTER, false)
            .iter()
            .map(|d| d.alias.as_str())
            .collect();
        assert_eq!(near, vec!["K380"], "without names: hidden");
        let all: Vec<&str> = st
            .nearby(ADAPTER, true)
            .iter()
            .map(|d| d.address.as_str())
            .collect();
        assert_eq!(all, vec!["AA:BB:CC:DD:EE:02", "AA:BB:CC:DD:EE:01"]);
        assert_eq!(st.adapter().map(|a| a.path.as_str()), Some(ADAPTER));
    }

    #[test]
    fn kinds_from_icon_and_class() {
        let st = state();
        let k = |p: &str| kind(st.device(p).unwrap());
        assert_eq!(k(HEADSET), Kind::Headset);
        assert_eq!(k(MOUSE), Kind::Mouse);
        assert_eq!(k(NAMELESS), Kind::Other);
        let class = |c: u32| {
            kind(&Device {
                class: c,
                ..Device::default()
            })
        };
        assert_eq!(class(0x240418), Kind::Headphones);
        assert_eq!(class(0x5a020c), Kind::Phone);
        assert_eq!(class(0x000540), Kind::Keyboard);
        assert_eq!(class(0x002580), Kind::Mouse);
        assert_eq!(class(0x000508), Kind::GameController);
        assert_eq!(class(0x10010c), Kind::Computer);
        assert_eq!(Kind::Headset.words(), "Headset");
        assert_eq!(Kind::Other.words(), "Bluetooth device");
    }

    #[test]
    fn services_in_words_and_audio() {
        let st = state();
        let h = st.device(HEADSET).unwrap();
        assert_eq!(services(&h.uuids), vec!["Music", "Calls", "Media controls"]);
        assert!(is_audio(h));
        assert!(!is_audio(st.device(MOUSE).unwrap()));
        assert_eq!(
            services(&["00001124-0000-1000-8000-00805F9B34FB".to_string()]),
            vec!["Keyboard, mouse or controller"]
        );
        assert!(services(&["not-a-uuid".to_string()]).is_empty());
    }

    #[test]
    fn status_and_names() {
        let st = state();
        assert_eq!(
            status(st.device(HEADSET).unwrap()),
            "Connected · Battery 80 %"
        );
        assert_eq!(status(st.device(MOUSE).unwrap()), "Not connected");
        let mut b = st.device(MOUSE).unwrap().clone();
        b.blocked = true;
        assert_eq!(status(&b), "Blocked");
        assert!(has_name(st.device(KEYBOARD).unwrap()));
        assert!(!has_name(st.device(NAMELESS).unwrap()));
    }

    #[test]
    fn prompts_in_plain_words() {
        let (_, q) = prompt(&Request::Confirm(42), "Pixel 9", Kind::Phone);
        assert_eq!(q, "Does Pixel 9 show 000042?");
        let (_, q) = prompt(&Request::DisplayPasskey(123456), "K380", Kind::Keyboard);
        assert_eq!(q, "Type 123456 on K380, then press Enter.");
        let (_, q) = prompt(&Request::DisplayPinCode("0000".into()), "Car", Kind::Other);
        assert_eq!(q, "Enter 0000 on Car.");
        let (_, q) = prompt(&Request::Passkey, "Watch", Kind::Watch);
        assert_eq!(q, "Type the code Watch shows.");
        let (h, q) = prompt(&Request::Authorize, "Pixel 9", Kind::Phone);
        assert_eq!(h, "Pair with Pixel 9?");
        assert_eq!(q, "Pixel 9 wants to pair with this computer.");
        let (_, q) = prompt(
            &Request::AuthorizeService("0000110a-0000-1000-8000-00805f9b34fb".into()),
            "Pixel 9",
            Kind::Phone,
        );
        assert_eq!(q, "Pixel 9 wants to use music on this computer.");
        assert!(
            prompt(&Request::PinCode, "Old", Kind::Other)
                .1
                .contains("0000")
        );
        assert!(!Request::DisplayPasskey(1).waits());
        assert!(Request::Confirm(1).waits());
    }

    #[test]
    fn errors_in_words() {
        assert_eq!(
            error_words("org.bluez.Error.AuthenticationCanceled"),
            "Pairing was cancelled."
        );
        assert_eq!(
            error_words("org.bluez.Error.Failed"),
            "Bluetooth didn't take the change."
        );
    }

    #[test]
    fn typed_codes() {
        assert_eq!(passkey(" 012345 "), Some(12345));
        assert_eq!(passkey("1234567"), None);
        assert_eq!(passkey("12a4"), None);
        assert_eq!(passkey(""), None);
        assert!(pin_ok("0000"));
        assert!(!pin_ok(""));
        assert!(!pin_ok("12345678901234567"));
    }
}
