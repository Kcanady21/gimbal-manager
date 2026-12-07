// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Accessibility (M17), as the person: GTK's settings through
//! GSettings (apps follow through the settings portal), and
//! `~/.config/mango/accessibility.conf`, which Mango reloads on its own when
//! it changes. No password.

use std::path::{Path, PathBuf};

use gio::prelude::*;
use gm_core::accessibility::{FILE_NAME, Gtk};

const INTERFACE: &str = "org.gnome.desktop.interface";
const A11Y: &str = "org.gnome.desktop.a11y.interface";

/// A schema's settings, or `None` when it isn't installed (GIO aborts on a
/// missing schema).
fn settings(schema: &str) -> Option<gio::Settings> {
    let source = gio::SettingsSchemaSource::default()?;
    source.lookup(schema, true)?;
    Some(gio::Settings::new(schema))
}

/// GTK's values now; defaults for what can't be read.
pub fn read_gtk() -> Gtk {
    let mut g = Gtk::default();
    if let Some(s) = settings(INTERFACE) {
        g.text_scale = s.double("text-scaling-factor");
        g.cursor_size = s.int("cursor-size");
        g.animations = s.boolean("enable-animations");
    }
    if let Some(s) = settings(A11Y) {
        g.high_contrast = s.boolean("high-contrast");
    }
    g
}

/// Writes GTK's values that differ from what's set.
pub fn write_gtk(g: &Gtk) -> Result<(), String> {
    let now = read_gtk();
    let fail = |e: glib::BoolError| format!("Couldn't save the setting: {e}");
    if let Some(s) = settings(INTERFACE) {
        if (now.text_scale - g.text_scale).abs() > 1e-6 {
            s.set_double("text-scaling-factor", g.text_scale)
                .map_err(fail)?;
        }
        if now.cursor_size != g.cursor_size {
            s.set_int("cursor-size", g.cursor_size).map_err(fail)?;
        }
        if now.animations != g.animations {
            s.set_boolean("enable-animations", g.animations)
                .map_err(fail)?;
        }
    } else {
        return Err("GTK's settings aren't installed on this computer.".into());
    }
    if let Some(s) = settings(A11Y)
        && now.high_contrast != g.high_contrast
    {
        s.set_boolean("high-contrast", g.high_contrast)
            .map_err(fail)?;
    }
    gio::Settings::sync();
    Ok(())
}

/// Where the file goes: beside Mango's config.
pub fn file_path() -> PathBuf {
    glib::user_config_dir().join("mango").join(FILE_NAME)
}

/// Writes the file whole.
pub fn write_file(path: &Path, text: &str) -> Result<(), String> {
    crate::keyboard::write_whole(path, text, "the accessibility settings")
}
