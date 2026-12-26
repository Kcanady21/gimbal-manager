// SPDX-License-Identifier: GPL-3.0-or-later
//! Hold a key for accents (gimbal-manager-prompts/M7-hold-for-accents.md):
//! the alternatives for each key, what the input method does with each key
//! press and release, where it's off, and its settings. No Wayland here:
//! `gimbal-accents` turns key events into `Input`s and carries out the
//! `Output`s.
//!
//! The gesture (HA2, Kyle): hold a key that has alternatives and, after the
//! key repeat delay, a popup shows them. Tab or → moves on, Shift+Tab or ←
//! back, 1–9 pick one, Space or Enter type the chosen one, Esc keeps the
//! plain key. Any other key keeps the plain key, then does what it does.
//!
//! Every key types on the press (M31, Kyle: M7's "typed when it's let go"
//! made typing lag): a key with alternatives is sent pressed and released at
//! once, so the app never repeats it, and its own release is swallowed. A
//! pick replaces the plain letter already in the field.

use serde::{Deserialize, Serialize};

/// The alternatives for a lower-case character, most used first (HA3).
fn lower(c: char) -> &'static [&'static str] {
    match c {
        'a' => &["á", "à", "â", "ä", "ã", "å", "ā", "æ"],
        'c' => &["ç", "ć", "č"],
        'e' => &["é", "è", "ê", "ë", "ē", "ė", "ę"],
        'i' => &["í", "ì", "î", "ï", "ī", "į"],
        'l' => &["ł"],
        'n' => &["ñ", "ń"],
        'o' => &["ó", "ò", "ô", "ö", "õ", "ø", "ō", "œ"],
        's' => &["ß", "ś", "š"],
        'u' => &["ú", "ù", "û", "ü", "ū"],
        'y' => &["ý", "ÿ"],
        'z' => &["ž", "ź", "ż"],
        '-' => &["–", "—"],
        '?' => &["¿"],
        '!' => &["¡"],
        '$' => &["€", "£", "¥", "¢"],
        '"' => &["“", "”"],
        '\'' => &["‘", "’"],
        _ => &[],
    }
}

/// The alternatives for a character typed (capitals for a capital), the
/// plain one first.
pub fn alternatives(c: char) -> Vec<String> {
    let base = c.to_lowercase().next().unwrap_or(c);
    let list = lower(base);
    if list.is_empty() {
        return Vec::new();
    }
    let upper = c.is_uppercase();
    let mut v = vec![c.to_string()];
    for a in list {
        if upper {
            // "ß" has no single capital in common use: kept as it is.
            let up: String = a.to_uppercase();
            v.push(if up.chars().count() == 1 {
                up
            } else {
                (*a).to_string()
            });
        } else {
            v.push((*a).to_string());
        }
    }
    v
}

/// A key as the machine sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sym {
    /// A key that types this character (with Shift already applied).
    Char(char),
    Tab,
    BackTab,
    Left,
    Right,
    Space,
    Enter,
    Escape,
    /// A modifier on its own (Shift, Ctrl, …): passed on, changes nothing.
    Modifier,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
    /// `plain`: no Ctrl, Alt or Super held (a shortcut is never held back).
    Press {
        key: u32,
        sym: Sym,
        plain: bool,
    },
    Release {
        key: u32,
    },
    /// The hold delay passed.
    Timer,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Output {
    /// Pass the key on to the app, pressed or released.
    Forward {
        key: u32,
        pressed: bool,
    },
    /// Replace `delete`, the plain letter just typed before the cursor,
    /// with `text` (M31 TP2).
    Replace {
        delete: String,
        text: String,
    },
    /// Show (or redraw) the popup: the choices, the chosen one.
    Show {
        choices: Vec<String>,
        chosen: usize,
    },
    Hide,
    /// Start the hold timer (the key repeat delay).
    StartTimer,
    StopTimer,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
enum State {
    #[default]
    Idle,
    /// A key with alternatives is down, already typed, its timer running.
    Held { key: u32, c: char },
    /// The popup is open.
    Open {
        key: u32,
        choices: Vec<String>,
        chosen: usize,
    },
}

/// The input method's state for one text field.
#[derive(Debug, Default)]
pub struct Machine {
    state: State,
    /// Keys whose press wasn't passed on: their release isn't either.
    swallowed: Vec<u32>,
    /// Keys passed on as pressed and not yet as released, without Ctrl, Shift
    /// and the like: nothing repeats those.
    down: Vec<u32>,
}

impl Machine {
    pub fn new() -> Machine {
        Machine::default()
    }

    pub fn is_open(&self) -> bool {
        matches!(self.state, State::Open { .. })
    }

    /// The field went away: the plain letter is already typed, so only the
    /// timer and the popup go (M31 TP5).
    ///
    /// What is still down is released here. A shortcut that leads to another
    /// field (Ctrl+Shift+T, a new tab) does that with its key down. When the
    /// key comes up just as the keyboard is let go of, that never gets here,
    /// and the app would repeat the key until the next one. If it does come
    /// later, the app hears of it twice, which does nothing.
    pub fn reset(&mut self) -> Vec<Output> {
        let mut out = match std::mem::take(&mut self.state) {
            State::Held { .. } => vec![Output::StopTimer],
            State::Open { .. } => vec![Output::Hide],
            State::Idle => Vec::new(),
        };
        self.swallowed.clear();
        out.extend(self.down.drain(..).map(|key| Output::Forward {
            key,
            pressed: false,
        }));
        out
    }

    pub fn handle(&mut self, input: Input) -> Vec<Output> {
        let out = self.step(input);
        let modifier = matches!(
            input,
            Input::Press {
                sym: Sym::Modifier,
                ..
            }
        );
        for o in &out {
            if let Output::Forward { key, pressed } = o {
                self.down.retain(|k| k != key);
                if *pressed && !modifier {
                    self.down.push(*key);
                }
            }
        }
        out
    }

    fn step(&mut self, input: Input) -> Vec<Output> {
        match (std::mem::take(&mut self.state), input) {
            // Nothing held.
            (State::Idle, Input::Press { key, sym, plain }) => {
                if let Sym::Char(c) = sym
                    && plain
                    && !alternatives(c).is_empty()
                {
                    // Typed now, pressed and released at once so the app
                    // never repeats it (M31 TP1); the real release is
                    // swallowed.
                    self.state = State::Held { key, c };
                    self.swallowed.push(key);
                    return vec![
                        Output::Forward { key, pressed: true },
                        Output::Forward {
                            key,
                            pressed: false,
                        },
                        Output::StartTimer,
                    ];
                }
                vec![Output::Forward { key, pressed: true }]
            }
            (State::Idle, Input::Release { key }) => self.release(key),
            (State::Idle, Input::Timer) => Vec::new(),

            // A key with alternatives is down (already typed).
            (State::Held { key, .. }, Input::Release { key: k }) if k == key => {
                // A tap: nothing more to type.
                let mut out = vec![Output::StopTimer];
                out.extend(self.release(k));
                out
            }
            (State::Held { key, c }, Input::Release { key: k }) => {
                self.state = State::Held { key, c };
                self.release(k)
            }
            (State::Held { .. }, Input::Press { key: k, sym, plain }) => {
                // Another key: no hold any more; nothing was held back, so
                // the order is kept as typed (TP4).
                let mut out = vec![Output::StopTimer];
                out.extend(self.step(Input::Press { key: k, sym, plain }));
                out
            }
            (State::Held { key, c }, Input::Timer) => {
                let choices = alternatives(c);
                self.state = State::Open {
                    key,
                    choices: choices.clone(),
                    chosen: 1.min(choices.len() - 1),
                };
                vec![Output::Show {
                    choices,
                    chosen: 1.min(alternatives(c).len() - 1),
                }]
            }

            // The popup is open.
            (
                State::Open {
                    key,
                    choices,
                    chosen,
                },
                Input::Press { key: k, sym, .. },
            ) => {
                let n = choices.len();
                let moved = |to: usize, me: &mut Machine| {
                    me.swallowed.push(k);
                    me.state = State::Open {
                        key,
                        choices: choices.clone(),
                        chosen: to,
                    };
                    vec![Output::Show {
                        choices: choices.clone(),
                        chosen: to,
                    }]
                };
                match sym {
                    Sym::Tab | Sym::Right => moved((chosen + 1) % n, self),
                    Sym::BackTab | Sym::Left => moved((chosen + n - 1) % n, self),
                    Sym::Modifier => {
                        self.state = State::Open {
                            key,
                            choices,
                            chosen,
                        };
                        vec![Output::Forward {
                            key: k,
                            pressed: true,
                        }]
                    }
                    Sym::Space | Sym::Enter => {
                        self.swallowed.push(k);
                        pick(&choices, chosen)
                    }
                    Sym::Escape => {
                        // The plain letter is already typed: it stays.
                        self.swallowed.push(k);
                        vec![Output::Hide]
                    }
                    Sym::Char(d) if d.is_ascii_digit() && d != '0' => {
                        let i = d as usize - '0' as usize;
                        if i < n {
                            self.swallowed.push(k);
                            pick(&choices, i)
                        } else {
                            self.state = State::Open {
                                key,
                                choices,
                                chosen,
                            };
                            self.swallowed.push(k);
                            Vec::new()
                        }
                    }
                    _ => {
                        // Any other key: the plain one stays, then that key.
                        let mut out = vec![Output::Hide];
                        out.extend(self.step(Input::Press {
                            key: k,
                            sym,
                            plain: true,
                        }));
                        out
                    }
                }
            }
            (
                State::Open {
                    key,
                    choices,
                    chosen,
                },
                Input::Release { key: k },
            ) => {
                self.state = State::Open {
                    key,
                    choices,
                    chosen,
                };
                self.release(k)
            }
            (s @ State::Open { .. }, Input::Timer) => {
                self.state = s;
                Vec::new()
            }
        }
    }

    /// A release: passed on unless its press wasn't.
    fn release(&mut self, key: u32) -> Vec<Output> {
        if let Some(i) = self.swallowed.iter().position(|k| *k == key) {
            self.swallowed.remove(i);
            return Vec::new();
        }
        vec![Output::Forward {
            key,
            pressed: false,
        }]
    }
}

/// The popup closes on a pick; choice 0 is the plain letter, already typed.
fn pick(choices: &[String], i: usize) -> Vec<Output> {
    if i == 0 {
        return vec![Output::Hide];
    }
    vec![
        Output::Hide,
        Output::Replace {
            delete: choices[0].clone(),
            text: choices[i].clone(),
        },
    ]
}

/// Terminals: off there (Kyle). Known app IDs, matched without case.
pub const TERMINALS: &[&str] = &[
    "com.mitchellh.ghostty",
    "ghostty",
    "kitty",
    "foot",
    "footclient",
    "alacritty",
    "org.wezfurlong.wezterm",
    "org.kde.konsole",
    "org.gnome.console",
    "org.gnome.terminal",
    "xterm",
];

/// A text field's purpose, as text-input-v3 says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Purpose {
    #[default]
    Normal,
    Password,
    Pin,
    Terminal,
}

/// The settings (HA5, HA8): `~/.config/gimbal/accents.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccentsSettings {
    #[serde(default = "on")]
    pub on: bool,
    /// App IDs where it's off (Kyle's per-app list).
    #[serde(default, rename = "offIn")]
    pub off_in: Vec<String>,
}

fn on() -> bool {
    true
}

impl Default for AccentsSettings {
    fn default() -> Self {
        AccentsSettings {
            on: true,
            off_in: Vec::new(),
        }
    }
}

impl AccentsSettings {
    pub const FILE_NAME: &'static str = "accents.json";

    pub fn parse(text: Option<&str>) -> AccentsSettings {
        text.and_then(|t| serde_json::from_str(t).ok())
            .unwrap_or_default()
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default() + "\n"
    }

    /// Whether it works in this field of this app (HA4).
    pub fn active(&self, purpose: Purpose, app: Option<&str>) -> bool {
        if !self.on || purpose != Purpose::Normal {
            return false;
        }
        let Some(app) = app else { return true };
        let a = app.to_lowercase();
        !TERMINALS.iter().any(|t| *t == a) && !self.off_in.iter().any(|o| o.to_lowercase() == a)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(key: u32, c: char) -> Input {
        Input::Press {
            key,
            sym: Sym::Char(c),
            plain: true,
        }
    }

    fn key(key: u32, sym: Sym) -> Input {
        Input::Press {
            key,
            sym,
            plain: true,
        }
    }

    const E: u32 = 18;
    const R: u32 = 19;
    const TAB: u32 = 15;
    const SPACE: u32 = 57;

    #[test]
    fn the_table() {
        assert_eq!(alternatives('e')[..3], ["e", "é", "è"]);
        assert_eq!(alternatives('E')[..3], ["E", "É", "È"]);
        assert_eq!(alternatives('S'), vec!["S", "ß", "Ś", "Š"]);
        assert!(alternatives('k').is_empty());
        assert_eq!(alternatives('$')[1], "€");
    }

    fn fwd(key: u32, pressed: bool) -> Output {
        Output::Forward { key, pressed }
    }

    /// A key with alternatives: typed on the press (M31 TP1).
    fn typed(key: u32) -> Vec<Output> {
        vec![fwd(key, true), fwd(key, false), Output::StartTimer]
    }

    fn replace(delete: &str, text: &str) -> Output {
        Output::Replace {
            delete: delete.into(),
            text: text.into(),
        }
    }

    #[test]
    fn a_tap_types_on_the_press() {
        let mut m = Machine::new();
        assert_eq!(m.handle(press(E, 'e')), typed(E));
        // Its release isn't passed on: the app already had one.
        assert_eq!(m.handle(Input::Release { key: E }), vec![Output::StopTimer]);
        // A key without alternatives goes straight on.
        assert_eq!(m.handle(press(37, 'k')), vec![fwd(37, true)]);
        assert_eq!(m.handle(Input::Release { key: 37 }), vec![fwd(37, false)]);
        // A shortcut (Ctrl+E) is passed on as it is, release too.
        assert_eq!(
            m.handle(Input::Press {
                key: E,
                sym: Sym::Char('e'),
                plain: false
            }),
            vec![fwd(E, true)]
        );
        assert_eq!(m.handle(Input::Release { key: E }), vec![fwd(E, false)]);
    }

    #[test]
    fn hold_tab_tab_space_replaces_the_letter() {
        let mut m = Machine::new();
        // Typed once on the press, never again while held.
        assert_eq!(m.handle(press(E, 'e')), typed(E));
        let shown = m.handle(Input::Timer);
        assert_eq!(
            shown,
            vec![Output::Show {
                choices: alternatives('e'),
                chosen: 1
            }]
        );
        assert!(m.is_open());
        // Letting go keeps it open, and the release isn't passed on.
        assert!(m.handle(Input::Release { key: E }).is_empty());
        m.handle(key(TAB, Sym::Tab));
        assert!(m.handle(Input::Release { key: TAB }).is_empty());
        m.handle(key(TAB, Sym::Tab));
        assert!(m.handle(Input::Release { key: TAB }).is_empty());
        let out = m.handle(key(SPACE, Sym::Space));
        assert_eq!(out, vec![Output::Hide, replace("e", "ê")]);
        assert!(m.handle(Input::Release { key: SPACE }).is_empty());
        assert!(!m.is_open());
    }

    #[test]
    fn digits_escape_arrows_and_another_key() {
        let mut m = Machine::new();
        m.handle(press(E, 'e'));
        m.handle(Input::Timer);
        assert_eq!(
            m.handle(key(4, Sym::Char('3'))),
            vec![Output::Hide, replace("e", "ê")]
        );
        // Esc: the plain letter stays; nothing to type.
        m.handle(press(E, 'e'));
        m.handle(Input::Timer);
        assert_eq!(m.handle(key(1, Sym::Escape)), vec![Output::Hide]);
        // ← back to the plain one, then Space: it stays.
        m.handle(press(E, 'e'));
        m.handle(Input::Timer);
        m.handle(key(105, Sym::Left));
        assert_eq!(m.handle(key(SPACE, Sym::Space)), vec![Output::Hide]);
        // ← from the plain one wraps to the last.
        m.handle(press(E, 'e'));
        m.handle(Input::Timer);
        m.handle(key(105, Sym::Left));
        let out = m.handle(key(105, Sym::Left));
        assert_eq!(
            out,
            vec![Output::Show {
                choices: alternatives('e'),
                chosen: alternatives('e').len() - 1
            }]
        );
        // Another letter: the plain one stays, then that letter.
        assert_eq!(m.handle(press(R, 'r')), vec![Output::Hide, fwd(R, true)]);
        assert_eq!(m.handle(Input::Release { key: R }), vec![fwd(R, false)]);
    }

    #[test]
    fn fast_typing_keeps_its_order() {
        let mut m = Machine::new();
        // e down, r down, e up, r up: "er", each on its press.
        assert_eq!(m.handle(press(E, 'e')), typed(E));
        assert_eq!(
            m.handle(press(R, 'r')),
            vec![Output::StopTimer, fwd(R, true)]
        );
        assert!(m.handle(Input::Release { key: E }).is_empty());
        assert_eq!(m.handle(Input::Release { key: R }), vec![fwd(R, false)]);
        // e down, a down (both have alternatives): each typed on its press.
        assert_eq!(m.handle(press(E, 'e')), typed(E));
        let mut both = vec![Output::StopTimer];
        both.extend(typed(30));
        assert_eq!(m.handle(press(30, 'a')), both);
        assert!(m.handle(Input::Release { key: E }).is_empty());
        // The old hold's timer is gone: only a's counts.
        assert_eq!(
            m.handle(Input::Timer),
            vec![Output::Show {
                choices: alternatives('a'),
                chosen: 1
            }]
        );
        // The field goes: the popup closes, nothing typed or taken back.
        assert_eq!(m.reset(), vec![Output::Hide]);
        assert!(m.handle(Input::Timer).is_empty());
        // Held, not open, when the field goes: only the timer stops.
        m.handle(press(E, 'e'));
        assert_eq!(m.reset(), vec![Output::StopTimer]);
    }

    /// Ctrl+Shift+T in Gimbal Terminal: the new tab's box takes over while T is
    /// down, and "ttttt" stood in it (Dec 25).
    #[test]
    fn what_is_still_down_comes_up_when_the_field_goes() {
        const CTRL: u32 = 29;
        const T: u32 = 20;
        let mut m = Machine::new();
        let t = Input::Press {
            key: T,
            sym: Sym::Char('t'),
            plain: false,
        };
        m.handle(key(CTRL, Sym::Modifier));
        assert_eq!(m.handle(t), vec![fwd(T, true)]);
        // Ctrl may well be held for the next shortcut.
        assert_eq!(m.reset(), vec![fwd(T, false)]);
        assert!(m.reset().is_empty());
        // The real one, if it comes after all.
        assert_eq!(m.handle(Input::Release { key: T }), vec![fwd(T, false)]);
        // What came up before isn't told again, a key with alternatives neither.
        m.handle(t);
        m.handle(Input::Release { key: T });
        m.handle(press(E, 'e'));
        assert_eq!(m.reset(), vec![Output::StopTimer]);
        // A key that closed the popup and was passed on.
        m.handle(press(E, 'e'));
        m.handle(Input::Timer);
        m.handle(press(R, 'r'));
        assert_eq!(m.reset(), vec![fwd(R, false)]);
    }

    #[test]
    fn capitals_and_where_it_is_off() {
        let mut m = Machine::new();
        assert_eq!(m.handle(press(E, 'E')), typed(E));
        assert_eq!(
            m.handle(Input::Timer),
            vec![Output::Show {
                choices: alternatives('E'),
                chosen: 1
            }]
        );
        assert_eq!(
            m.handle(key(SPACE, Sym::Enter)),
            vec![Output::Hide, replace("E", "É")]
        );
        // s → ß: a two-byte letter replaces a one-byte one.
        m.handle(press(31, 's'));
        m.handle(Input::Timer);
        assert_eq!(
            m.handle(key(SPACE, Sym::Space)),
            vec![Output::Hide, replace("s", "ß")]
        );
        let s = AccentsSettings::default();
        assert!(s.active(Purpose::Normal, Some("org.mozilla.firefox")));
        assert!(!s.active(Purpose::Password, Some("org.mozilla.firefox")));
        assert!(!s.active(Purpose::Terminal, None));
        assert!(!s.active(Purpose::Normal, Some("com.mitchellh.ghostty")));
        let s = AccentsSettings {
            on: true,
            off_in: vec!["SomeGame".into()],
        };
        assert!(!s.active(Purpose::Normal, Some("somegame")));
        assert!(
            !AccentsSettings {
                on: false,
                off_in: vec![]
            }
            .active(Purpose::Normal, None)
        );
        assert_eq!(AccentsSettings::parse(Some(&s.to_json())), s);
        assert_eq!(
            AccentsSettings::parse(Some("{}")),
            AccentsSettings::default()
        );
    }
}
