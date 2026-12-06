// SPDX-License-Identifier: GPL-3.0-or-later
//! `gm-net`: drives the code behind Settings → Network (gm-core's VPN and
//! IP settings, gm-network's `net`) from a terminal, for checking it in the
//! build VM against test gateways. Not shipped. Keys come from environment
//! variables (test values only), never argv.
//!
//! gm-net overview
//! gm-net add-ipsec NAME GATEWAY GROUP USER [GATEWAY-ID] [IKE,ESP]   (key: GM_NET_GROUP_KEY)
//! gm-net add-wireguard FILE
//! gm-net import-openvpn FILE
//! gm-net up NAME | down NAME | forget NAME
//! gm-net all-traffic NAME on|off
//! gm-net ip4 NAME auto [DNS…] | ip4 NAME manual ADDRESS/PREFIX ROUTER [DNS…]
//! gm-net details-wired

use std::process::ExitCode;

use gm_core::ipconfig::Ip4;
use gm_core::vpn::{Ipsec, WireGuard};
use gm_network::net;

async fn find(name: &str) -> Result<gm_core::vpn::Vpn, String> {
    net::overview()
        .await?
        .vpns
        .into_iter()
        .find(|v| v.name == name)
        .ok_or_else(|| format!("no VPN called {name}"))
}

async fn run(args: Vec<String>) -> Result<(), String> {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    match a.as_slice() {
        ["overview"] => {
            let o = net::overview().await?;
            for w in &o.wired {
                println!("wired {}: {}", w.interface, w.subtitle());
            }
            if let Some(w) = &o.wifi {
                println!("wifi: {}", w.name);
            }
            for v in &o.vpns {
                println!(
                    "vpn {}: {} (all traffic: {})",
                    v.name,
                    v.subtitle(),
                    !v.only_own_networks
                );
            }
        }
        ["add-ipsec", name, gw, group, user, rest @ ..] => {
            let props = rest.get(1).copied().unwrap_or("");
            let mut p = props.split(',');
            let f = Ipsec {
                name: name.to_string(),
                gateway: gw.to_string(),
                group: group.to_string(),
                user: user.to_string(),
                gateway_id: rest.first().copied().unwrap_or("").to_string(),
                group_key: std::env::var("GM_NET_GROUP_KEY").unwrap_or_default(),
                ike: p.next().unwrap_or("").to_string(),
                esp: p.next().unwrap_or("").to_string(),
                ..Ipsec::default()
            };
            f.check()?;
            println!("added {}", net::add(&f.settings()).await?);
        }
        ["add-wireguard", file] => {
            let text = std::fs::read_to_string(file).map_err(|e| e.to_string())?;
            let wg = WireGuard::parse(&text)?;
            let name = std::path::Path::new(file)
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            println!("added {}", net::add(&wg.settings(&name)).await?);
        }
        ["import-openvpn", file] => println!(
            "imported {}",
            net::import_openvpn(std::path::Path::new(file))?
        ),
        ["up", name] => println!("active {}", net::activate(&find(name).await?.path).await?),
        ["down", name] => {
            let v = find(name).await?;
            net::deactivate(v.active.as_deref().ok_or("not on")?).await?
        }
        ["forget", name] => net::delete(&find(name).await?.path).await?,
        ["all-traffic", name, on] => {
            net::set_only_own_networks(&find(name).await?.path, *on != "on").await?
        }
        ["ip4", name, "auto", dns @ ..] | ["ip4", name, "manual", _, _, dns @ ..] => {
            let o = net::overview().await?;
            let settings = o
                .wired
                .iter()
                .find(|w| w.connection == *name)
                .map(|w| w.settings.clone())
                .or_else(|| {
                    o.vpns
                        .iter()
                        .find(|v| v.name == *name)
                        .map(|v| v.path.clone())
                })
                .ok_or("no such connection")?;
            let manual = a[2] == "manual";
            let ip = Ip4 {
                manual,
                address: if manual {
                    a[3].to_string()
                } else {
                    String::new()
                },
                router: if manual {
                    a[4].to_string()
                } else {
                    String::new()
                },
                dns: dns.iter().map(|d| d.to_string()).collect(),
            };
            net::set_ip4(&settings, &ip).await?;
            println!("ipv4 now: {:?}", net::ip4(&settings).await?);
        }
        ["details-wired"] => {
            let o = net::overview().await?;
            for w in &o.wired {
                for (t, v) in net::details(Some(&w.device), None).await?.lines() {
                    println!("{t}: {v}");
                }
            }
        }
        _ => return Err("see the usage at the top of gm-net.rs".into()),
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match glib::MainContext::default().block_on(run(args)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("gm-net: {e}");
            ExitCode::FAILURE
        }
    }
}
