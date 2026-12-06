// SPDX-License-Identifier: GPL-3.0-or-later
//! Hold a key for accents (gimbal-manager-prompts/M7-hold-for-accents.md):
//! the alternatives for each key, what the input method does with each key
//! press and release, where it's off, and its settings. No Wayland here:
//! `gimbal-accents` turns key events into `Input`s and carries out the
//! `Output`s.
//!
//! The gesture (HA2, Kyle): hold a key that has alternatives and, after the
//! key repeat delay, a popup shows them. Tab or → moves on, Shift+Tab or ←
//! back, 1–9 pick one, Space or Enter type the chosen one, Esc types the
//! plain key. Any other key types the plain key, then does what it does. A
//! quick tap types the key as before; the held key is typed when it's let go
//! (or when another key comes), never lost or out of order.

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
    /// Type this text into the field.
    Commit(String),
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
    /// A key with alternatives is down and held back.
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
}

impl Machine {
    pub fn new() -> Machine {
        Machine::default()
    }

    pub fn is_open(&self) -> bool {
        matches!(self.state, State::Open { .. })
    }

    /// The field went away: whatever is held back is typed.
    pub fn reset(&mut self) -> Vec<Output> {
        let out = match std::mem::take(&mut self.state) {
            State::Held { key, .. } => {
                vec![Output::StopTimer, Output::Forward { key, pressed: true }]
            }
            State::Open { choices, .. } => {
                vec![Output::Hide, Output::Commit(choices[0].clone())]
            }
            State::Idle => Vec::new(),
        };
        self.swallowed.clear();
        out
    }

    pub fn handle(&mut self, input: Input) -> Vec<Output> {
        match (std::mem::take(&mut self.state), input) {
            // Nothing held.
            (State::Idle, Input::Press { key, sym, plain }) => {
                if let Sym::Char(c) = sym
                    && plain
                    && !alternatives(c).is_empty()
                {
                    self.state = State::Held { key, c };
                    return vec![Output::StartTimer];
                }
                vec![Output::Forward { key, pressed: true }]
            }
            (State::Idle, Input::Release { key }) => self.release(key),
            (State::Idle, Input::Timer) => Vec::new(),

            // A key is held back.
            (State::Held { key, .. }, Input::Release { key: k }) if k == key => {
                // A tap: typed now.
                vec![
                    Output::StopTimer,
                    Output::Forward { key, pressed: true },
                    Output::Forward {
                        key,
                        pressed: false,
                    },
                ]
            }
            (State::Held { key, c }, Input::Release { key: k }) => {
                self.state = State::Held { key, c };
                self.release(k)
            }
            (State::Held { key, .. }, Input::Press { key: k, sym, plain }) => {
                // Another key first: the held one is typed, in order. Its
                // release, later, goes on as usual.
                let mut out = vec![Output::StopTimer, Output::Forward { key, pressed: true }];
                out.extend(self.handle(Input::Press { key: k, sym, plain }));
                out
            }
            (State::Held { key, c }, Input::Timer) => {
                let choices = alternatives(c);
                self.swallowed.push(key);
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
                        vec![Output::Hide, Output::Commit(choices[chosen].clone())]
                    }
                    Sym::Escape => {
                        self.swallowed.push(k);
                        vec![Output::Hide, Output::Commit(choices[0].clone())]
                    }
                    Sym::Char(d) if d.is_ascii_digit() && d != '0' => {
                        let i = d as usize - '0' as usize;
                        if i < n {
                            self.swallowed.push(k);
                            vec![Output::Hide, Output::Commit(choices[i].clone())]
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
                        // Any other key: the plain one, then that key.
                        let mut out = vec![Output::Hide, Output::Commit(choices[0].clone())];
                        out.extend(self.handle(Input::Press {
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

    #[test]
    fn a_tap_types_the_key_as_before() {
        let mut m = Machine::new();
        assert_eq!(m.handle(press(E, 'e')), vec![Output::StartTimer]);
        assert_eq!(
            m.handle(Input::Release { key: E }),
            vec![
                Output::StopTimer,
                Output::Forward {
                    key: E,
                    pressed: true
                },
                Output::Forward {
                    key: E,
                    pressed: false
                },
            ]
        );
        // A key without alternatives goes straight on.
        assert_eq!(
            m.handle(press(37, 'k')),
            vec![Output::Forward {
                key: 37,
                pressed: true
            }]
        );
        assert_eq!(
            m.handle(Input::Release { key: 37 }),
            vec![Output::Forward {
                key: 37,
                pressed: false
            }]
        );
        // A shortcut (Ctrl+E) is never held back.
        assert_eq!(
            m.handle(Input::Press {
                key: E,
                sym: Sym::Char('e'),
                plain: false
            }),
            vec![Output::Forward {
                key: E,
                pressed: true
            }]
        );
    }

    #[test]
    fn hold_tab_tab_space_types_the_third() {
        let mut m = Machine::new();
        m.handle(press(E, 'e'));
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
        let out = m.handle(key(SPACE, Sym::Space));
        assert_eq!(out, vec![Output::Hide, Output::Commit("è".into())]);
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
            vec![Output::Hide, Output::Commit("ê".into())]
        );
        // Esc: the plain key.
        m.handle(press(E, 'e'));
        m.handle(Input::Timer);
        assert_eq!(
            m.handle(key(1, Sym::Escape)),
            vec![Output::Hide, Output::Commit("e".into())]
        );
        // ← from the first wraps to the last.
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
        // Another letter: the plain key, then that letter.
        let out = m.handle(press(R, 'r'));
        assert_eq!(
            out,
            vec![
                Output::Hide,
                Output::Commit("e".into()),
                Output::Forward {
                    key: R,
                    pressed: true
                }
            ]
        );
        assert_eq!(
            m.handle(Input::Release { key: R }),
            vec![Output::Forward {
                key: R,
                pressed: false
            }]
        );
    }

    #[test]
    fn fast_typing_keeps_its_order() {
        let mut m = Machine::new();
        // e down, r down, e up, r up: "er".
        assert_eq!(m.handle(press(E, 'e')), vec![Output::StartTimer]);
        assert_eq!(
            m.handle(press(R, 'r')),
            vec![
                Output::StopTimer,
                Output::Forward {
                    key: E,
                    pressed: true
                },
                Output::Forward {
                    key: R,
                    pressed: true
                },
            ]
        );
        assert_eq!(
            m.handle(Input::Release { key: E }),
            vec![Output::Forward {
                key: E,
                pressed: false
            }]
        );
        assert_eq!(
            m.handle(Input::Release { key: R }),
            vec![Output::Forward {
                key: R,
                pressed: false
            }]
        );
        // e down, a down (both have alternatives): e typed, a held.
        m.handle(press(E, 'e'));
        assert_eq!(
            m.handle(press(30, 'a')),
            vec![
                Output::StopTimer,
                Output::Forward {
                    key: E,
                    pressed: true
                },
                Output::StartTimer,
            ]
        );
        // The field goes: the held key is typed.
        assert_eq!(
            m.reset(),
            vec![
                Output::StopTimer,
                Output::Forward {
                    key: 30,
                    pressed: true
                }
            ]
        );
    }

    #[test]
    fn capitals_and_where_it_is_off() {
        let mut m = Machine::new();
        m.handle(press(E, 'E'));
        assert_eq!(
            m.handle(Input::Timer),
            vec![Output::Show {
                choices: alternatives('E'),
                chosen: 1
            }]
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
