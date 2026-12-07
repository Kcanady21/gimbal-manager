// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Accessibility (gimbal-manager-prompts/M17-accessibility.md):
//! the choices, what the page shows from GTK's settings and Mango's file,
//! and `~/.config/mango/accessibility.conf` both ways.
//!
//! - Text size and high contrast are GTK's (`text-scaling-factor`,
//!   `org.gnome.desktop.a11y.interface high-contrast`); apps follow through
//!   the settings portal.
//! - Pointer size and reduce animation go to both GTK and Mango (AC2).
//! - Shake to find is Mango's (`cursor_shake`, A1); Gimbal's config turns it
//!   on (AC5), this file can turn it off.

/// Text sizes (GTK's `text-scaling-factor`).
pub const TEXT_SIZES: [(f64, &str); 3] = [(1.0, "Normal"), (1.25, "Large"), (1.5, "Larger")];

/// Pointer sizes (Mango's `cursor_size`, GTK's `cursor-size`).
pub const POINTER_SIZES: [(u32, &str); 4] = [
    (24, "Normal"),
    (32, "Large"),
    (48, "Larger"),
    (64, "Largest"),
];

/// The file's name beside Mango's config.
pub const FILE_NAME: &str = "accessibility.conf";

/// GTK's values (`org.gnome.desktop.interface`, `…a11y.interface`).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Gtk {
    pub text_scale: f64,
    pub cursor_size: i32,
    pub animations: bool,
    pub high_contrast: bool,
}

impl Default for Gtk {
    fn default() -> Gtk {
        Gtk {
            text_scale: 1.0,
            cursor_size: 24,
            animations: true,
            high_contrast: false,
        }
    }
}

/// `accessibility.conf`: only what it sets. Unset values follow Gimbal's
/// config.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MangoFile {
    pub cursor_size: Option<u32>,
    pub animations: Option<bool>,
    pub shake: Option<bool>,
}

impl MangoFile {
    /// Reads the file; other lines are ignored (the file is Gimbal
    /// Manager's, written whole).
    pub fn parse(text: &str) -> MangoFile {
        let mut f = MangoFile::default();
        for line in text.lines() {
            let line = line.trim();
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let v = v.trim();
            match k.trim() {
                "cursor_size" => f.cursor_size = v.parse().ok(),
                "animations" => f.animations = v.parse::<u8>().ok().map(|n| n != 0),
                "cursor_shake" => f.shake = v.parse::<u8>().ok().map(|n| n != 0),
                _ => {}
            }
        }
        f
    }

    /// The file's text.
    pub fn to_text(&self) -> String {
        let mut out = String::from(
            "# Written by Gimbal Manager (Settings → Accessibility). Mango reads it after\n# Gimbal's own settings.\n",
        );
        if let Some(s) = self.cursor_size {
            out.push_str(&format!("cursor_size={s}\n"));
        }
        if let Some(a) = self.animations {
            let n = u8::from(a);
            out.push_str(&format!("animations={n}\nlayer_animations={n}\n"));
        }
        if let Some(s) = self.shake {
            out.push_str(&format!("cursor_shake={}\n", u8::from(s)));
        }
        out
    }
}

/// What the page shows.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// Index into `TEXT_SIZES`.
    pub text: usize,
    pub high_contrast: bool,
    /// Index into `POINTER_SIZES`.
    pub pointer: usize,
    pub shake: bool,
    pub reduce_animation: bool,
}

fn nearest<T: Copy>(choices: &[(T, &str)], value: f64, as_f64: impl Fn(T) -> f64) -> usize {
    choices
        .iter()
        .enumerate()
        .min_by(|a, b| {
            let da = (as_f64(a.1.0) - value).abs();
            let db = (as_f64(b.1.0) - value).abs();
            da.total_cmp(&db)
        })
        .map(|(i, _)| i)
        .unwrap_or(0)
}

impl Settings {
    /// From GTK's values and the file. Mango's pointer size wins when the
    /// file has one; shake to find is on unless the file turns it off
    /// (AC5); animation is reduced when either side has it off.
    pub fn read(gtk: &Gtk, file: &MangoFile) -> Settings {
        let pointer = file
            .cursor_size
            .map(f64::from)
            .unwrap_or(f64::from(gtk.cursor_size));
        Settings {
            text: nearest(&TEXT_SIZES, gtk.text_scale, |v| v),
            high_contrast: gtk.high_contrast,
            pointer: nearest(&POINTER_SIZES, pointer, f64::from),
            shake: file.shake.unwrap_or(true),
            reduce_animation: !gtk.animations || file.animations == Some(false),
        }
    }

    /// GTK's values for these settings.
    pub fn gtk(&self) -> Gtk {
        Gtk {
            text_scale: TEXT_SIZES[self.text.min(TEXT_SIZES.len() - 1)].0,
            cursor_size: POINTER_SIZES[self.pointer.min(POINTER_SIZES.len() - 1)].0 as i32,
            animations: !self.reduce_animation,
            high_contrast: self.high_contrast,
        }
    }

    /// The file for these settings: the pointer size always (so Mango and
    /// GTK agree), animations only when reduced, the shake always.
    pub fn file(&self) -> MangoFile {
        MangoFile {
            cursor_size: Some(POINTER_SIZES[self.pointer.min(POINTER_SIZES.len() - 1)].0),
            animations: self.reduce_animation.then_some(false),
            shake: Some(self.shake),
        }
    }
}

/// A choice's words with its size: "Large (125%)", "Larger (48)".
pub fn text_words(i: usize) -> String {
    let (v, name) = TEXT_SIZES[i.min(TEXT_SIZES.len() - 1)];
    format!("{name} ({}%)", (v * 100.0).round() as u32)
}

pub fn pointer_words(i: usize) -> String {
    let (v, name) = POINTER_SIZES[i.min(POINTER_SIZES.len() - 1)];
    format!("{name} ({v})")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_both_ways() {
        let f = MangoFile {
            cursor_size: Some(48),
            animations: Some(false),
            shake: Some(true),
        };
        let text = f.to_text();
        assert!(
            text.contains("cursor_size=48\nanimations=0\nlayer_animations=0\ncursor_shake=1\n")
        );
        assert_eq!(MangoFile::parse(&text), f);
        assert_eq!(MangoFile::parse("junk\nbad=line\n"), MangoFile::default());
        let empty = MangoFile::default().to_text();
        assert!(!empty.contains('='), "{empty}");
    }

    #[test]
    fn the_page_from_gtk_and_the_file() {
        // Nothing set: Gimbal's defaults, shake on.
        let s = Settings::read(&Gtk::default(), &MangoFile::default());
        assert_eq!(
            s,
            Settings {
                text: 0,
                high_contrast: false,
                pointer: 0,
                shake: true,
                reduce_animation: false
            }
        );
        // Set elsewhere: the nearest choices.
        let gtk = Gtk {
            text_scale: 1.3,
            cursor_size: 40,
            animations: false,
            high_contrast: true,
        };
        let s = Settings::read(&gtk, &MangoFile::default());
        assert_eq!(
            (s.text, s.pointer, s.reduce_animation, s.high_contrast),
            (1, 1, true, true)
        );
        // Mango's file wins for the pointer; the file turns the shake off.
        let f = MangoFile {
            cursor_size: Some(64),
            animations: None,
            shake: Some(false),
        };
        let s = Settings::read(&Gtk::default(), &f);
        assert_eq!((s.pointer, s.shake), (3, false));
        let s = Settings::read(
            &Gtk::default(),
            &MangoFile {
                animations: Some(false),
                ..MangoFile::default()
            },
        );
        assert!(s.reduce_animation);
    }

    #[test]
    fn what_each_side_gets() {
        let s = Settings {
            text: 2,
            high_contrast: true,
            pointer: 2,
            shake: false,
            reduce_animation: true,
        };
        assert_eq!(
            s.gtk(),
            Gtk {
                text_scale: 1.5,
                cursor_size: 48,
                animations: false,
                high_contrast: true
            }
        );
        assert_eq!(
            s.file(),
            MangoFile {
                cursor_size: Some(48),
                animations: Some(false),
                shake: Some(false)
            }
        );
        // Animation not reduced: the file leaves it to Gimbal's config.
        let s = Settings {
            reduce_animation: false,
            ..s
        };
        assert_eq!(s.file().animations, None);
        assert_eq!(text_words(1), "Large (125%)");
        assert_eq!(pointer_words(3), "Largest (64)");
    }
}
