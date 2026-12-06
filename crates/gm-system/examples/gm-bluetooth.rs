// SPDX-License-Identifier: GPL-3.0-or-later
//! `gm-bluetooth`: Settings → Bluetooth from a terminal (M5), for the build
//! VM. Not shipped. `list` only reads. DEVICE is an address or a BlueZ
//! object path; the first adapter is used.
//!
//! gm-bluetooth list | power 0|1 | name NAME
//! gm-bluetooth scan SECONDS | pair DEVICE | connect DEVICE | disconnect DEVICE
//! gm-bluetooth trust DEVICE 0|1 | block DEVICE 0|1 | rename DEVICE NAME|"" | forget DEVICE
//! gm-bluetooth find SECONDS   (discoverable, this app as the default agent)
//!
//! The agent's questions are answered from GM_BT_ANSWER (yes, no, pin:0000,
//! passkey:123456), or else asked on the terminal.

use std::io::{BufRead, Write};
use std::process::ExitCode;
use std::time::Duration;

use gm_core::bluetooth::{self as bt, Answer, Request};
use gm_system::bluetooth::{AgentEvent, Bluetooth};

fn print(st: &bt::State) {
    println!(
        "Radio: soft-blocked={} hard-blocked={}",
        st.radio.soft_blocked, st.radio.hard_blocked
    );
    for a in &st.adapters {
        println!(
            "Adapter {} {} \"{}\" powered={} discoverable={}",
            a.path, a.address, a.name, a.powered, a.discoverable
        );
        println!("  My devices:");
        for d in st.paired(&a.path) {
            println!(
                "    {} {:<28} {:<16} {} trusted={} services={:?}",
                d.address,
                d.alias,
                bt::kind(d).words(),
                bt::status(d),
                d.trusted,
                bt::services(&d.uuids)
            );
        }
        println!("  Nearby:");
        for d in st.nearby(&a.path, true) {
            println!(
                "    {} {:<28} {:<16} rssi={:?} named={}",
                d.address,
                d.alias,
                bt::kind(d).words(),
                d.rssi,
                bt::has_name(d)
            );
        }
    }
}

fn answer(p: &gm_system::bluetooth::Prompt, st: &bt::State) -> Option<Answer> {
    let d = p.device_in(st);
    let name = if d.alias.is_empty() {
        p.device.clone()
    } else {
        d.alias.clone()
    };
    let (h, q) = bt::prompt(&p.request, &name, bt::kind(&d));
    println!("[agent] {h}: {q}");
    if !p.request.waits() {
        return None;
    }
    let text = std::env::var("GM_BT_ANSWER").unwrap_or_else(|_| {
        print!("> ");
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        let _ = std::io::stdin().lock().read_line(&mut line);
        line.trim().to_string()
    });
    let a = match &p.request {
        Request::PinCode => Answer::Pin(text.trim_start_matches("pin:").to_string()),
        Request::Passkey => {
            Answer::Passkey(bt::passkey(text.trim_start_matches("passkey:")).unwrap_or(0))
        }
        _ if text == "yes" || text == "y" => Answer::Yes,
        _ => Answer::No,
    };
    println!("[agent] answered {a:?}");
    Some(a)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let ctx = glib::MainContext::default();
    let _guard = ctx.acquire();
    let r: Result<(), String> = ctx.block_on(async {
        let b = Bluetooth::connect();
        for _ in 0..50 {
            if b.is_live() || b.has_failed() {
                break;
            }
            glib::timeout_future(Duration::from_millis(100)).await;
        }
        if !b.is_live() {
            return Err("BlueZ didn't answer".into());
        }
        let a: Vec<&str> = args.iter().map(String::as_str).collect();
        let st = b.state();
        let adapter = st.adapter().map(|x| x.path.clone()).unwrap_or_default();
        let device = |i: usize| -> String {
            let want = a.get(i).copied().unwrap_or("");
            st.devices
                .iter()
                .find(|d| d.address.eq_ignore_ascii_case(want) || d.path == want)
                .map(|d| d.path.clone())
                .unwrap_or_else(|| want.to_string())
        };
        let flag = |i: usize| a.get(i) == Some(&"1");
        let secs = |i: usize| a.get(i).and_then(|s| s.parse::<u64>().ok()).unwrap_or(10);
        let agent = |default: bool| {
            let b2 = b.clone();
            b.agent(default, move |e| match e {
                AgentEvent::Ask(p) => match answer(&p, &b2.state()) {
                    Some(x) => p.answer(x),
                    None => drop(p),
                },
                AgentEvent::Cancel => println!("[agent] cancelled"),
            })
        };
        let r = match a.first().copied().unwrap_or("list") {
            "list" => {
                print(&st);
                Ok(())
            }
            "power" => b.set_powered(&adapter, flag(1)).await,
            "name" => {
                b.set_adapter_name(&adapter, a.get(1).copied().unwrap_or(""))
                    .await
            }
            "scan" => {
                b.discover(&adapter, true).await?;
                glib::timeout_future(Duration::from_secs(secs(1))).await;
                let r = b.discover(&adapter, false).await;
                print(&b.state());
                r
            }
            "pair" => {
                let _agent = agent(false).await?;
                b.pair(&device(1)).await.map(|note| {
                    println!(
                        "paired{}",
                        note.map(|n| format!(" ({n})")).unwrap_or_default()
                    );
                })
            }
            "connect" => b.set_connected(&device(1), true).await,
            "disconnect" => b.set_connected(&device(1), false).await,
            "trust" => b.set_trusted(&device(1), flag(2)).await,
            "block" => b.set_blocked(&device(1), flag(2)).await,
            "rename" => {
                b.set_alias(&device(1), a.get(2).copied().unwrap_or(""))
                    .await
            }
            "forget" => b.forget(&device(1)).await,
            "find" => {
                let _agent = agent(true).await?;
                b.set_discoverable(&adapter, true).await?;
                println!("discoverable and the default agent for {}s", secs(1));
                glib::timeout_future(Duration::from_secs(secs(1))).await;
                b.set_discoverable(&adapter, false).await
            }
            other => Err(format!("unknown command {other}")),
        };
        // Let the last answer and any change arrive before exiting.
        glib::timeout_future(Duration::from_millis(300)).await;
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
