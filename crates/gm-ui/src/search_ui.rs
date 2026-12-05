// SPDX-License-Identifier: GPL-3.0-or-later
//! One search for apps across NixOS and Flathub (gimbal-manager-prompts/
//! P5b-flatpaks-and-search.md, part 3).

use crate::apps_page::AppsPage;

/// The kind an installed Flatpak is also installed as (F15), if any.
pub fn installed_twin_of_flatpak(_page: &AppsPage, _id: &str) -> Option<String> {
    None
}
