// SPDX-License-Identifier: GPL-3.0-or-later
//! `gm-wifi`: drives gm-network's real NetworkManager code from a terminal,
//! for checking it in the build VM (hwsim radios, hostapd) without a display.
//! Not shipped. The password comes from `GM_WIFI_PASSWORD`, never argv.
//!
//! gm-wifi list
//! gm-wifi radio on|off
//! gm-wifi join NAME                       (open, or saved)
//! gm-wifi join-psk NAME                   (WPA personal)
//! gm-wifi join-eap NAME USER [--ttls] [--pap] [--ca FILE | --no-ca] [--domain D]
//! gm-wifi join-hidden NAME open|psk
//! gm-wifi forget NAME
//! gm-wifi autoconnect NAME on|off

use std::process::ExitCode;

use gm_core::settings::{Ca, Enterprise, Inner, Join, Method};
use gm_core::wifi::Security;
use gm_network::{Source, Target};

fn password() -> String {
    std::env::var("GM_WIFI_PASSWORD").unwrap_or_default()
}

async fn run(args: Vec<String>) -> Result<(), String> {
    let src = Source::NetworkManager;
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let state = gm_network::state(&src, false).await?;
    let find = |name: &str| {
        state
            .lists
            .in_range
            .iter()
            .find(|n| n.name == name)
            .cloned()
    };
    let saved = |name: &str| {
        state
            .lists
            .in_range
            .iter()
            .filter_map(|n| n.saved.clone())
            .chain(state.lists.out_of_range.iter().cloned())
            .find(|s| s.name() == name)
    };
    match a.as_slice() {
        ["list"] => {
            let s = gm_network::state(&src, true).await?;
            println!("enabled={} no_device={}", s.enabled, s.no_device);
            for n in &s.lists.in_range {
                println!(
                    "in-range {:?} {} {:?} connected={} saved={}",
                    n.name,
                    n.strength,
                    n.security,
                    n.connected,
                    n.saved
                        .as_ref()
                        .map(|s| s.autoconnect.to_string())
                        .unwrap_or("no".into())
                );
            }
            for s in &s.lists.out_of_range {
                println!(
                    "saved-only {:?} {:?} autoconnect={}",
                    s.name(),
                    s.security,
                    s.autoconnect
                );
            }
            Ok(())
        }
        ["radio", on] => gm_network::set_enabled(&src, *on == "on").await,
        ["join", name] => {
            if let Some(s) = saved(name) {
                return gm_network::connect(&src, &Target::Saved(s)).await;
            }
            let n = find(name).ok_or("not in range")?;
            let join = if n.security == Security::Owe {
                Join::Owe
            } else {
                Join::Open
            };
            gm_network::connect(
                &src,
                &Target::New {
                    ssid: name.as_bytes().to_vec(),
                    ap_path: Some(n.ap_path),
                    join,
                },
            )
            .await
        }
        ["join-psk", name] => {
            let n = find(name).ok_or("not in range")?;
            let join = Join::Personal {
                security: n.security,
                password: password(),
            };
            gm_network::connect(
                &src,
                &Target::New {
                    ssid: name.as_bytes().to_vec(),
                    ap_path: Some(n.ap_path),
                    join,
                },
            )
            .await
        }
        ["join-eap", name, user, rest @ ..] => {
            let n = find(name).ok_or("not in range")?;
            let mut e = Enterprise {
                user: user.to_string(),
                password: password(),
                ..Enterprise::default()
            };
            let mut it = rest.iter();
            while let Some(flag) = it.next() {
                match *flag {
                    "--ttls" => e.method = Method::Ttls,
                    "--pap" => e.inner = Inner::Pap,
                    "--no-ca" => e.ca = Ca::DontCheck,
                    "--ca" => {
                        let path = it.next().ok_or("--ca FILE")?;
                        let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
                        e.ca = Ca::Certificate {
                            name: path.to_string(),
                            der: gm_core::settings::certificate_der(&bytes)?,
                        };
                    }
                    "--domain" => e.domain = it.next().ok_or("--domain D")?.to_string(),
                    other => return Err(format!("unknown flag {other}")),
                }
            }
            e.check()?;
            gm_network::connect(
                &src,
                &Target::New {
                    ssid: name.as_bytes().to_vec(),
                    ap_path: Some(n.ap_path),
                    join: Join::Enterprise(e),
                },
            )
            .await
        }
        ["join-hidden", name, kind] => {
            let join = match *kind {
                "open" => Join::Open,
                _ => Join::Personal {
                    security: Security::Psk,
                    password: password(),
                },
            };
            gm_network::connect(
                &src,
                &Target::New {
                    ssid: name.as_bytes().to_vec(),
                    ap_path: None,
                    join,
                },
            )
            .await
        }
        ["forget", name] => gm_network::forget(&src, &saved(name).ok_or("not saved")?).await,
        ["autoconnect", name, on] => {
            gm_network::set_autoconnect(&src, &saved(name).ok_or("not saved")?, *on == "on").await
        }
        _ => Err("see the usage at the top of examples/gm-wifi.rs".into()),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match glib::MainContext::default().block_on(run(args)) {
        Ok(()) => {
            println!("ok");
            ExitCode::SUCCESS
        }
        Err(e) => {
            println!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
