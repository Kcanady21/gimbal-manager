// SPDX-License-Identifier: GPL-3.0-or-later
//! `gm-displays`: the Displays page's screens from a terminal (M2), for the
//! build VM. Not shipped.
//!
//! gm-displays list
//! gm-displays set CONNECTOR [mode=WxH@HZ] [pos=X,Y] [scale=S] [rotate=0..3]
//!                 [on|off] [vrr=0|1] [--test] [--save]
//! gm-displays mirror SOURCE TARGET | gm-displays mirror off
//!
//! `set` applies (or with --test only asks); --save also writes
//! ~/.config/mango/monitors.conf.

use std::process::ExitCode;

use gm_core::displays::{self, Mirror};
use gm_system::displays::{Displays, Paths, save, set_mirror};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let ctx = glib::MainContext::default();
    let _g = ctx.acquire();
    let Some(d) = Displays::connect() else {
        eprintln!("This desktop doesn't offer wlr-output-management.");
        return ExitCode::FAILURE;
    };
    match args.first().map(String::as_str) {
        Some("list") | None => {
            let all = d.screens();
            for s in &all {
                println!(
                    "{} \"{}\" {} {} at {},{} scale {} rotate {} vrr {} (make {:?} model {:?} serial {:?}; rule by {})",
                    s.connector,
                    s.name(&all),
                    if s.enabled { "on" } else { "off" },
                    s.current
                        .map(|(w, h, r)| format!("{w}x{h}@{}", displays::hz_label(r)))
                        .unwrap_or_else(|| "-".into()),
                    s.x,
                    s.y,
                    displays::scale_label(s.scale),
                    s.transform,
                    s.vrr,
                    s.make,
                    s.model,
                    s.serial,
                    if s.uses_connector(&all) {
                        "connector"
                    } else {
                        "make/model/serial"
                    }
                );
                let modes: Vec<String> = s
                    .modes
                    .iter()
                    .map(|m| {
                        format!(
                            "{}x{}@{}{}",
                            m.width,
                            m.height,
                            displays::hz_label(m.refresh_mhz),
                            if m.preferred { "*" } else { "" }
                        )
                    })
                    .collect();
                println!("  modes: {}", modes.join(" "));
            }
            ExitCode::SUCCESS
        }
        Some("set") => {
            let Some(conn) = args.get(1) else {
                eprintln!("set CONNECTOR ...");
                return ExitCode::FAILURE;
            };
            let mut want = d.screens();
            let Some(s) = want.iter_mut().find(|s| &s.connector == conn) else {
                eprintln!("no screen {conn}");
                return ExitCode::FAILURE;
            };
            for a in &args[2..] {
                if let Some(v) = a.strip_prefix("mode=") {
                    let (wh, hz) = v.split_once('@').unwrap_or((v, "60"));
                    let (w, h) = wh.split_once('x').unwrap_or(("0", "0"));
                    let hz: f64 = hz.trim_end_matches("Hz").parse().unwrap_or(60.0);
                    s.current = Some((
                        w.parse().unwrap_or(0),
                        h.parse().unwrap_or(0),
                        (hz * 1000.0).round() as i32,
                    ));
                } else if let Some(v) = a.strip_prefix("pos=") {
                    let (x, y) = v.split_once(',').unwrap_or(("0", "0"));
                    s.x = x.parse().unwrap_or(0);
                    s.y = y.parse().unwrap_or(0);
                } else if let Some(v) = a.strip_prefix("scale=") {
                    s.scale = v.parse().unwrap_or(1.0);
                } else if let Some(v) = a.strip_prefix("rotate=") {
                    s.transform = v.parse().unwrap_or(0);
                } else if let Some(v) = a.strip_prefix("vrr=") {
                    s.vrr = v == "1";
                } else if a == "on" {
                    s.enabled = true;
                } else if a == "off" {
                    s.enabled = false;
                }
            }
            let test_only = args.iter().any(|a| a == "--test");
            let r = if test_only {
                ctx.block_on(d.test(&want))
            } else {
                ctx.block_on(d.apply(&want))
            };
            match r {
                Ok(()) => println!("{}", if test_only { "test: ok" } else { "applied" }),
                Err(e) => {
                    eprintln!("{}", e.message());
                    return ExitCode::FAILURE;
                }
            }
            if args.iter().any(|a| a == "--save") {
                displays::normalize(&mut want);
                if let Err(e) = save(&Paths::of_user(), &want) {
                    eprintln!("{e}");
                    return ExitCode::FAILURE;
                }
                println!("saved");
            }
            ExitCode::SUCCESS
        }
        Some("mirror") => {
            let m = match (args.get(1), args.get(2)) {
                (Some(off), None) if off == "off" => None,
                (Some(src), Some(tgt)) => Some(Mirror {
                    source: src.clone(),
                    target: tgt.clone(),
                }),
                _ => {
                    eprintln!("mirror SOURCE TARGET | mirror off");
                    return ExitCode::FAILURE;
                }
            };
            match set_mirror(&d, &Paths::of_user(), m.as_ref()) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("{e}");
                    ExitCode::FAILURE
                }
            }
        }
        Some(other) => {
            eprintln!("unknown command {other}");
            ExitCode::FAILURE
        }
    }
}
