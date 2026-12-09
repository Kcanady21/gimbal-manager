// SPDX-License-Identifier: GPL-3.0-or-later
//! The Library's app icons (0.39.2; Kyle's laptop, Dec 9: every installed
//! app showed the same generic icon). Read from the installed `.desktop`
//! files: the system profile's (NixOS packages, recipes, imported `.deb`s),
//! the person's home-manager profile and `~/.local/share/applications`
//! (AppImages). An app is matched by its package name (the store path the
//! `.desktop` file links into) or, failing that, by its name.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use gtk::gio;
use gtk::gio::prelude::*;

/// Icons by package name and by app name (lowercase).
#[derive(Default)]
pub struct Icons {
    by_package: HashMap<String, gio::Icon>,
    by_name: HashMap<String, gio::Icon>,
}

impl Icons {
    /// Reads the installed `.desktop` files. Hidden and NoDisplay entries
    /// still count: an app's main entry is sometimes one of them.
    pub fn load() -> Self {
        let mut icons = Icons::default();
        let user = std::env::var("USER").unwrap_or_default();
        let folders: Vec<PathBuf> = vec![
            PathBuf::from("/run/current-system/sw/share/applications"),
            PathBuf::from(format!("/etc/profiles/per-user/{user}/share/applications")),
            gtk::glib::user_data_dir().join("applications"),
        ];
        for folder in folders {
            let Ok(entries) = std::fs::read_dir(&folder) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) != Some("desktop") {
                    continue;
                }
                icons.add(&path);
            }
        }
        icons
    }

    fn add(&mut self, path: &Path) {
        // GLib's key-file reader (GIO's DesktopAppInfo is in gio-unix, a
        // dependency this doesn't need).
        let file = gtk::glib::KeyFile::new();
        if file
            .load_from_file(path, gtk::glib::KeyFileFlags::NONE)
            .is_err()
        {
            return;
        }
        let Ok(value) = file.string("Desktop Entry", "Icon") else {
            return;
        };
        let value = value.trim();
        if value.is_empty() {
            return;
        }
        let icon: gio::Icon = if value.starts_with('/') {
            gio::FileIcon::new(&gio::File::for_path(value)).upcast()
        } else {
            gio::ThemedIcon::new(value).upcast()
        };
        // Every package along the links: a wrapper (discord) links to the
        // package that has the file (discord-unwrapped), and either may be
        // the app's name.
        let mut link = path.to_path_buf();
        for _ in 0..8 {
            let Ok(next) = std::fs::read_link(&link) else {
                break;
            };
            link = match link.parent() {
                Some(folder) => folder.join(next),
                None => next,
            };
            if let Some(package) = gm_core::apps::store_pname(&link.to_string_lossy()) {
                self.by_package
                    .entry(package)
                    .or_insert_with(|| icon.clone());
            }
        }
        if let Ok(name) = file.string("Desktop Entry", "Name") {
            self.by_name.entry(name.to_lowercase()).or_insert(icon);
        }
    }

    /// The icon for an app known by these package names or this name.
    pub fn find(&self, packages: &[&str], name: &str) -> Option<gio::Icon> {
        packages
            .iter()
            .find_map(|p| self.by_package.get(*p))
            .or_else(|| self.by_name.get(&name.to_lowercase()))
            // A package named for the start of the app's id: nixpkgs'
            // zoom-us is the package `zoom`.
            .or_else(|| {
                packages.iter().find_map(|p| {
                    self.by_package
                        .iter()
                        .filter(|(package, _)| p.starts_with(&format!("{package}-")))
                        .max_by_key(|(package, _)| package.len())
                        .map(|(_, icon)| icon)
                })
            })
            .cloned()
    }
}

/// The app's icon at the Library's size, or `fallback` (a symbolic icon).
pub fn image(icons: &Icons, packages: &[&str], name: &str, fallback: &str) -> gtk::Image {
    match icons.find(packages, name) {
        Some(icon) => {
            let image = gtk::Image::from_gicon(&icon);
            image.set_pixel_size(32);
            image
        }
        None => gtk::Image::from_icon_name(fallback),
    }
}
