// SPDX-License-Identifier: GPL-3.0-or-later
//! Gimbal Manager's Flatpak side from a terminal, for the build VM (P5b):
//!
//! ```text
//! gm-flatpak list                 installed apps, both installations
//! gm-flatpak updates              apps with an update waiting
//! gm-flatpak info ID              Flathub's details and the access lines
//! gm-flatpak catalog [FILE]       read Flathub's catalog (cached), timed
//! gm-flatpak parse FILE           read an AppStream file without the cache, timed
//! gm-flatpak search CATALOG PACKAGES INDEX WORDS…   build the search and query it, timed
//! gm-flatpak coverage CATALOG PACKAGES INDEX [N]    F12: how many Flatpaks get a NixOS
//!                                 kind, and N automatic matches to check by hand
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
        Some(cmd @ ("search" | "coverage")) if args.len() >= 4 => {
            let read = |p: &str| std::fs::read_to_string(p).unwrap_or_default();
            let start = Instant::now();
            let file = std::fs::File::open(&args[1]).unwrap_or_else(|e| {
                fail(&e.to_string());
                unreachable!()
            });
            let catalog = gm_core::catalog::parse(std::io::BufReader::with_capacity(1 << 20, file));
            let packages = gm_core::packages::PackageList::parse(Some(&read(&args[2])));
            let index = gm_core::nixindex::Index::parse(Some(&read(&args[3])));
            let loaded = start.elapsed().as_secs_f64();
            let start = Instant::now();
            let search = gm_core::search::SearchIndex::build(&catalog, &index, &packages);
            println!(
                "loaded {} Flatpaks, {} packages in {loaded:.3} s; index of {} apps built in {:.3} s",
                catalog.len(),
                packages.packages.len(),
                search.len(),
                start.elapsed().as_secs_f64()
            );
            if cmd == "search" {
                let q = args[4..].join(" ");
                let start = Instant::now();
                let r = search.query(&q, gm_core::search::Installed::default());
                println!("\"{q}\": {:.2} ms", start.elapsed().as_secs_f64() * 1000.0);
                for h in &r.apps {
                    println!("  {} [{}] {}", h.app.name, h.app.kinds(), h.app.summary);
                }
                for p in &r.more_from_nixos {
                    println!("  more: {} {} {}", p.attr, p.version, p.description);
                }
                return;
            }
            use gm_core::search::Matched;
            let (mut hand, mut auto) = (Vec::new(), Vec::new());
            for a in &catalog {
                match search
                    .for_flatpak(&a.id)
                    .and_then(|x| x.matched.map(|m| (m, x)))
                {
                    Some((Matched::HandList, _)) => hand.push(a.id.clone()),
                    Some((Matched::Automatic, x)) => auto.push(format!(
                        "{} \"{}\" {} = {} ({})",
                        a.id,
                        a.name,
                        a.homepage,
                        x.nix.as_ref().map(|n| n.attr.as_str()).unwrap_or(""),
                        x.nix.as_ref().map(|n| n.description.as_str()).unwrap_or("")
                    )),
                    None => {}
                }
            }
            println!(
                "{} Flatpaks: {} by the hand list, {} automatically, {} Flatpak only",
                catalog.len(),
                hand.len(),
                auto.len(),
                catalog.len() - hand.len() - auto.len()
            );
            // An even spread, not the first N: every (len / N)th.
            let n: usize = args.get(4).and_then(|n| n.parse().ok()).unwrap_or(30);
            let step = (auto.len() / n.max(1)).max(1);
            for line in auto.iter().step_by(step).take(n) {
                println!("  {line}");
            }
        }
        _ => fail(
            "usage: gm-flatpak list | updates | info ID | catalog | parse FILE | search CATALOG PACKAGES INDEX WORDS | coverage CATALOG PACKAGES INDEX [N]",
        ),
    }
}

fn fail(e: &str) {
    eprintln!("{e}");
    std::process::exit(1);
}
