// SPDX-License-Identifier: GPL-3.0-or-later
//! `gimbal-client`: asks gimbald for a system update from a terminal or a
//! timer (gimbal-manager-prompts/P5e-system-updates.md, S2, S5). gimbal-nix's
//! `gimbal update` and `gimbal apply` call it, and the nightly prepare timer
//! runs `gimbal-client prepare` as root. Polkit asks for the password (D7);
//! nothing here runs a rebuild itself.
//!
//! gimbal-client update [--keep-kernel]
//! gimbal-client apply
//! gimbal-client prepare
//!
//! Exit status: 0 done, 1 failed, 3 the kernel guard stopped the update.
//! With GM_APPS_SESSION=1 it talks to a test gimbald on the session bus.

use std::process::ExitCode;

use gm_system::{Client, Event};

fn show(event: Event) {
    match event {
        Event::Progress(_, stage) => {
            // One line per stage, not per percent.
            thread_local! {
                static LAST: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
            }
            LAST.with(|l| {
                if *l.borrow() != stage {
                    println!("{stage}…");
                    l.replace(stage);
                }
            });
        }
        Event::Log(line) => println!("    {line}"),
    }
}

async fn run(args: &[String]) -> Result<ExitCode, String> {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let client = if std::env::var("GM_APPS_SESSION").is_ok_and(|v| v == "1") {
        let bus = gio::bus_get_future(gio::BusType::Session)
            .await
            .map_err(|e| e.to_string())?;
        Client::on(bus)
    } else {
        Client::system().await?
    };
    let outcome = match a.as_slice() {
        ["update"] => client.update(false, show).await?,
        ["update", "--keep-kernel"] => client.update(true, show).await?,
        ["apply"] => client.apply(show).await?,
        ["prepare"] => client.prepare(show).await?,
        _ => {
            eprintln!("usage: gimbal-client update [--keep-kernel] | apply | prepare");
            return Ok(ExitCode::from(2));
        }
    };
    if outcome.ok {
        println!("{}", outcome.message);
        Ok(ExitCode::SUCCESS)
    } else {
        eprintln!("{}", outcome.message);
        if outcome
            .message
            .starts_with(gm_core::sysupdate::KERNEL_MESSAGE_START)
        {
            eprintln!("To keep your current kernel and update anyway: gimbal update --keep-kernel");
            Ok(ExitCode::from(3))
        } else {
            Ok(ExitCode::FAILURE)
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let ctx = glib::MainContext::new();
    let result = ctx
        .with_thread_default(|| ctx.block_on(run(&args)))
        .unwrap_or_else(|_| Err("couldn't start".into()));
    match result {
        Ok(code) => code,
        Err(e) => {
            eprintln!("gimbal: {e}");
            ExitCode::FAILURE
        }
    }
}
