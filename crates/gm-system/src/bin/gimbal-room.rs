// SPDX-License-Identifier: GPL-3.0-or-later
//! `gimbal-room` (gimbal-manager-prompts/M51-rooms.md):
//!
//! - `gimbal-room run APP -- PROGRAM ARGS…` starts an app you downloaded in
//!   its room (gm-system `room`). gimbal-nix's wrappers for imported .debs,
//!   AppImages and flake apps, and a command install's launchers, start
//!   through it. An app on the apt bridge's list (M30) gets the bridge's
//!   Ubuntu parts in the same room.
//! - Called as `dpkg` or `pkexec` (links in Gimbal Manager's package, M54):
//!   an app's own Update button, handed to Gimbal Manager (gm-system
//!   `ownupdate`).
//! - `gimbal-room fix-entries`: the menu and login entries apps wrote for
//!   themselves name the installed command, not one version's file (M54;
//!   gimbal-nix's user unit runs it when one changes).
//! - `gimbal-room pause` and `resume`: every room app at once.
//! - `gimbal-room notice APP TITLE BODY [ALLOW]` (used by `run`) shows a
//!   notice and opens the app's page when its button is pressed.

#![forbid(unsafe_code)]

use gio::prelude::*;
use gm_system::room::{self, Dirs};
use std::ffi::OsString;
use std::process::ExitCode;

const USAGE: &str = "usage: gimbal-room run APP -- PROGRAM [ARGS…]\n       gimbal-room pause | resume | fix-entries";

fn main() -> ExitCode {
    let mut called = std::env::args_os();
    if let Some(name) = called
        .next()
        .as_deref()
        .and_then(|n| std::path::Path::new(n).file_name())
        .and_then(|n| n.to_str())
        .filter(|n| gm_core::ownupdate::STAND_INS.contains(n))
    {
        let args: Vec<OsString> = called.collect();
        let code = gm_system::ownupdate::stand_in(name, &args);
        return ExitCode::from(code.clamp(0, 255) as u8);
    }
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let word = |i: usize| args.get(i).and_then(|a| a.to_str());
    match (word(0), word(1), word(2)) {
        (Some("run"), Some(app), Some("--")) if args.len() > 3 => {
            if !gm_core::rooms::id_ok(app) {
                eprintln!("gimbal-room: “{app}” isn't an app's id");
                return ExitCode::from(2);
            }
            let program = &args[3..];
            let extra = gm_system::aptbridge::for_room(app, program);
            let code = room::run(&Dirs::user(), app, program, extra);
            gm_system::aptbridge::after_room(app, program);
            ExitCode::from(code.clamp(0, 255) as u8)
        }
        (Some("pause"), None, None) => done(room::pause(true)),
        (Some("resume"), None, None) => done(room::pause(false)),
        (Some("fix-entries"), None, None) => {
            let n = room::fix_own_entries();
            if n > 0 {
                println!("{n} corrected");
            }
            ExitCode::SUCCESS
        }
        (Some("notice"), Some(app), Some(title)) => {
            notice(app, title, word(3).unwrap_or(""), word(4).unwrap_or(""));
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

fn done(r: Result<(), String>) -> ExitCode {
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("gimbal-room: {e}");
            ExitCode::FAILURE
        }
    }
}

/// The notice (B4). `allow`: what its button would allow, "answer" for a
/// caught change, or nothing.
fn notice(app: &str, title: &str, body: &str, allow: &str) {
    let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else {
        return;
    };
    let mut actions: Vec<String> = Vec::new();
    let mut button = |id: &str, label: String| actions.extend([id.to_string(), label]);
    match allow {
        "" => button("open", format!("Open {title}'s page")),
        "answer" => button("open", "Answer…".into()),
        _ => {
            button("keep", "Keep blocked".into());
            button("open", format!("Allow for {title}…"));
        }
    }
    let hints: std::collections::HashMap<String, glib::Variant> = [(
        "desktop-entry".to_string(),
        "io.github.kcanady21.GimbalManager".to_variant(),
    )]
    .into();
    let main = glib::MainLoop::new(None, false);
    let id = std::rc::Rc::new(std::cell::Cell::new(0u32));
    for signal in ["ActionInvoked", "NotificationClosed"] {
        let (m, id, app) = (main.clone(), id.clone(), app.to_string());
        #[allow(deprecated)]
        bus.signal_subscribe(
            Some("org.freedesktop.Notifications"),
            Some("org.freedesktop.Notifications"),
            Some(signal),
            Some("/org/freedesktop/Notifications"),
            None,
            gio::DBusSignalFlags::NONE,
            move |_, _, _, _, name, p| {
                if p.child_value(0).get::<u32>() != Some(id.get()) {
                    return;
                }
                if name == "ActionInvoked" && p.child_value(1).str() == Some("open") {
                    let _ = std::process::Command::new("gimbal-manager")
                        .args(["--room", &app])
                        .spawn();
                }
                m.quit();
            },
        );
    }
    let sent = bus.call_sync(
        Some("org.freedesktop.Notifications"),
        "/org/freedesktop/Notifications",
        "org.freedesktop.Notifications",
        "Notify",
        Some(
            &(
                "Gimbal Manager",
                0u32,
                "io.github.kcanady21.GimbalManager",
                title,
                body,
                actions,
                hints,
                -1i32,
            )
                .to_variant(),
        ),
        None,
        gio::DBusCallFlags::NONE,
        10_000,
        gio::Cancellable::NONE,
    );
    let Some(n) = sent.ok().and_then(|v| v.child_value(0).get::<u32>()) else {
        return;
    };
    id.set(n);
    // A notice left unanswered isn't waited for forever.
    let m = main.clone();
    glib::timeout_add_seconds_local_once(3600, move || m.quit());
    main.run();
}
