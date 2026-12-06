// SPDX-License-Identifier: GPL-3.0-or-later
//! `gm-sound`: Settings → Sound from a terminal (M4), for the build VM. Not
//! shipped. `list` only reads.
//!
//! gm-sound list
//! gm-sound default ID | volume ID PERCENT | mute ID 0|1 | balance ID BAL
//! gm-sound profile CARD INDEX | move STREAM NODE-NAME|default | test NODE-NAME CHANNEL

use std::process::ExitCode;

use gm_core::sound as snd;
use gm_system::sound::Sound;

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
    }
    println!("Apps:");
    for s in &st.streams {
        println!(
            "   {:>4} {:<24} {:>4}% on {:?} target {:?}{}",
            s.id,
            s.app,
            snd::volume_percent(&s.volumes),
            s.output,
            s.target,
            if s.system { " (system sounds)" } else { "" }
        );
    }
    println!("Cards:");
    for c in &st.cards {
        println!("   {:>4} {}", c.id, c.title);
        for (i, w) in snd::modes(c) {
            println!("        {} {i} {w}", mark(c.active == Some(i)));
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let ctx = glib::MainContext::new();
    let r = ctx.with_thread_default(|| {
        ctx.block_on(async {
            let Some(s) = Sound::connect() else {
                return Err("pw-dump couldn't be started".to_string());
            };
            for _ in 0..50 {
                if s.is_live() {
                    break;
                }
                glib::timeout_future(std::time::Duration::from_millis(100)).await;
            }
            let a: Vec<&str> = args.iter().map(String::as_str).collect();
            let n = |i: usize| a.get(i).and_then(|x| x.parse::<u32>().ok()).unwrap_or(0);
            let f = |i: usize| a.get(i).and_then(|x| x.parse::<f64>().ok()).unwrap_or(0.0);
            match a.first().copied().unwrap_or("list") {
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
                "profile" => s.set_profile(n(1), n(2)).await,
                "move" => {
                    let target = a.get(2).copied().filter(|t| *t != "default");
                    s.move_stream(n(1), target).await
                }
                "test" => {
                    s.test(a.get(1).unwrap_or(&""), a.get(2).unwrap_or(&"FL"))
                        .await
                }
                other => Err(format!("unknown command {other}")),
            }
        })
    });
    match r {
        Ok(Ok(())) => ExitCode::SUCCESS,
        Ok(Err(e)) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
        Err(_) => ExitCode::FAILURE,
    }
}
