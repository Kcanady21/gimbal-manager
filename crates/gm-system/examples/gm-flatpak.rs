// SPDX-License-Identifier: GPL-3.0-or-later
//! Gimbal Manager's Flatpak side from a terminal, for the build VM (P5b):
//!
//! ```text
//! gm-flatpak list                 installed apps, both installations
//! gm-flatpak updates              apps with an update waiting
//! gm-flatpak info ID              Flathub's details and the access lines
//! gm-flatpak catalog [FILE]       read Flathub's catalog (cached), timed
//! gm-flatpak parse FILE           read an AppStream file without the cache, timed
//! ```

use std::time::Instant;

use gm_core::flatpak::Ref;
use gm_system::flatpak::Flatpak;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let f = Flatpak::system();
    match args.first().map(String::as_str) {
        Some("list") => match f.installed() {
            Ok(apps) => {
                for a in apps {
                    println!(
                        "{}\t{}\t{}\t{:?}",
                        a.id,
                        a.display_name(),
                        a.version,
                        a.installation
                    );
                }
            }
            Err(e) => fail(&e),
        },
        Some("updates") => match f.updates() {
            Ok(u) => {
                for u in u {
                    println!("{}\t{}", u.id, u.version);
                }
            }
            Err(e) => fail(&e),
        },
        Some("info") if args.len() == 2 => match f.remote_info(&Ref::flathub_app(&args[1])) {
            Ok((info, access)) => {
                println!("{info:#?}");
                for line in access {
                    println!("- {line}");
                }
            }
            Err(e) => fail(&e),
        },
        Some("catalog") => {
            let start = Instant::now();
            let apps = f.catalog();
            println!(
                "{} apps in {:.3} s ({})",
                apps.len(),
                start.elapsed().as_secs_f64(),
                f.catalog_file().display()
            );
        }
        Some("parse") if args.len() == 2 => {
            let start = Instant::now();
            let file = std::fs::File::open(&args[1]).unwrap_or_else(|e| {
                fail(&e.to_string());
                unreachable!()
            });
            let apps = gm_core::catalog::parse(std::io::BufReader::with_capacity(1 << 20, file));
            let elapsed = start.elapsed().as_secs_f64();
            let verified = apps.iter().filter(|a| a.verified).count();
            let no_dev = apps.iter().filter(|a| a.developer.is_empty()).count();
            let closed = apps
                .iter()
                .filter(|a| a.open_source() == Some(false))
                .count();
            println!(
                "{} apps in {elapsed:.3} s: {verified} verified, {closed} not open source, {no_dev} without a developer",
                apps.len()
            );
        }
        _ => fail("usage: gm-flatpak list | updates | info ID | catalog | parse FILE"),
    }
}

fn fail(e: &str) {
    eprintln!("{e}");
    std::process::exit(1);
}
