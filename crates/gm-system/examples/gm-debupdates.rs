// SPDX-License-Identifier: GPL-3.0-or-later
//! Checks a `.deb` update hand list against the real sources (P5d, U2), for
//! the build VM: `gm-debupdates HAND_LIST.json INSTALLED.json` where the
//! hand list is `{package: source}` (gimbal-nix `lib/deb-updates.nix` as
//! JSON) and INSTALLED is `{package: version}`. One line per package.

use std::collections::BTreeMap;

use gm_core::apps::DebApp;
use gm_core::deb_update::{Known, SourceEntry, query};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [hand, installed] = args.as_slice() else {
        eprintln!("usage: gm-debupdates HAND_LIST.json INSTALLED.json");
        std::process::exit(2);
    };
    let hand: BTreeMap<String, SourceEntry> =
        serde_json::from_str(&std::fs::read_to_string(hand).unwrap()).unwrap();
    let installed: BTreeMap<String, String> =
        serde_json::from_str(&std::fs::read_to_string(installed).unwrap()).unwrap();
    let none = BTreeMap::new();
    for (id, entry) in &hand {
        let app = DebApp {
            id: id.clone(),
            version: installed.get(id).cloned().unwrap_or_default(),
            ..DebApp::default()
        };
        let known = Known {
            hand_list: &hand,
            saved: &none,
            own: &none,
        };
        let Some(q) = query(&app, known) else {
            println!("{id}\tNO SOURCE ({entry:?})");
            continue;
        };
        if q.source.is_fixed() {
            println!("{id}\tweekly\t{}", q.source.describe());
            continue;
        }
        match gm_system::deb_update::check_source(
            &q.source,
            id,
            &gm_system::appimage_update::fetch,
            &gm_system::deb_update::redirect,
        ) {
            Ok(a) => println!(
                "{id}\tfound {}\t{}\tchecksum={}\tsize={}\tnewer than {}: {}",
                a.version,
                a.file_name,
                a.sha256.is_some() || a.sha512.is_some(),
                a.size.map(|s| s.to_string()).unwrap_or("-".into()),
                app.version,
                gm_core::deb_update::is_newer(&app, &a)
            ),
            Err(e) => println!("{id}\tERROR {e}\t({})", q.source.describe()),
        }
    }
}
