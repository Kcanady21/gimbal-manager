// SPDX-License-Identifier: GPL-3.0-or-later
//! `gm-sound`: Settings → Sound from a terminal (M4), for the build VM. Not
//! shipped. `list` only reads.
//!
//! gm-sound list
//! gm-sound default ID | volume ID PERCENT | mute ID 0|1 | balance ID BAL(-1..1)
//! gm-sound profile CARD PROFILE-NAME | port ID PORT-NAME | move APP OUTPUT-ID|default
//! gm-sound test OUTPUT-NAME CHANNEL

use std::process::ExitCode;

use gm_core::sound as snd;
use gm_system::sound::Sound;

fn ports(e: &snd::Endpoint) {
    if e.ports.len() < 2 {
        return;
    }
    for p in &e.ports {
        println!(
            "          {} port {} = {} plugged={}",
            if e.port.as_ref() == Some(&p.name) {
                "*"
            } else {
                " "
            },
            p.name,
            p.title,
            p.plugged
        );
    }
}

fn print(st: &snd::State) {
    let mark = |d: bool| if d { "*" } else { " " };
    println!("Outputs:");
    for e in &st.outputs {
        println!(
            " {} {:>4} {:<40} {:>4}%{} plugged={} channels={:?} bal={:?}",
            mark(st.default_output.as_deref() == Some(&e.name)),
            e.id,
            e.title,
            snd::volume_percent(&e.volumes),
            if e.mute { " muted" } else { "" },
            e.plugged,
            e.channels,
            snd::balance(&e.volumes, &e.channels).map(|b| (b * 100.0).round() / 100.0)
        );
        ports(e);
    }
    println!("Inputs:");
    for e in &st.inputs {
        println!(
            " {} {:>4} {:<40} {:>4}%{}",
            mark(st.default_input.as_deref() == Some(&e.name)),
            e.id,
            e.title,
            snd::volume_percent(&e.volumes),
            if e.mute { " muted" } else { "" }
        );
        ports(e);
    }
    println!("Choices:");
    for output in [true, false] {
        for c in st.choices(output) {
            println!(
                " {} {:>4} {:<40} port={:?} plugged={}",
                mark(st.chosen(&c, output)),
                c.id,
                c.title,
                c.port,
                c.plugged
            );
        }
    }
    println!("Apps:");
    for s in &st.streams {
        println!(
            "   {:>4} {:<24} {:>4}%{} on {:?}{}",
            s.id,
            s.app,
            snd::volume_percent(&s.volumes),
            if s.mute { " muted" } else { "" },
            s.output,
            if s.system { " (system sounds)" } else { "" }
        );
    }
    println!("Cards:");
    for c in &st.cards {
        println!("   {:>4} {}", c.id, c.title);
        for (name, w) in snd::modes(c) {
            println!(
                "        {} {name}: {w}",
                mark(c.active.as_ref() == Some(&name))
            );
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let ctx = glib::MainContext::default();
    let _guard = ctx.acquire();
    let r: Result<(), String> = ctx.block_on(async {
        let s = Sound::connect().ok_or("couldn't make a PulseAudio context")?;
        for _ in 0..50 {
            if s.is_live() || s.has_failed() {
                break;
            }
            glib::timeout_future(std::time::Duration::from_millis(100)).await;
        }
        if !s.is_live() {
            return Err("PipeWire's PulseAudio server didn't answer".into());
        }
        let a: Vec<&str> = args.iter().map(String::as_str).collect();
        let n = |i: usize| a.get(i).and_then(|x| x.parse::<u32>().ok()).unwrap_or(0);
        let f = |i: usize| a.get(i).and_then(|x| x.parse::<f64>().ok()).unwrap_or(0.0);
        let r = match a.first().copied().unwrap_or("list") {
            "list" => {
                print(&s.state());
                Ok(())
            }
            "default" => s.set_default(n(1)).await,
            "volume" => s.set_volume(n(1), f(2)).await,
            "mute" => s.set_mute(n(1), a.get(2) == Some(&"1")).await,
            "balance" => {
                let st = s.state();
                let e = st.output(n(1)).ok_or("no such output")?;
                let top = snd::volume_percent(&e.volumes);
                s.set_channels(n(1), &snd::balanced(top, f(2))).await
            }
            "profile" => s.set_profile(n(1), a.get(2).copied().unwrap_or("")).await,
            "port" => s.set_port(n(1), a.get(2).copied().unwrap_or("")).await,
            "move" => {
                let target = a.get(2).and_then(|t| t.parse::<u32>().ok());
                s.move_stream(n(1), target).await
            }
            "test" => {
                s.test(
                    a.get(1).copied().unwrap_or(""),
                    a.get(2).copied().unwrap_or("FL"),
                )
                .await
            }
            other => Err(format!("unknown command {other}")),
        };
        // Let the last answer and any change arrive before exiting.
        glib::timeout_future(std::time::Duration::from_millis(300)).await;
        r
    });
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
