// SPDX-License-Identifier: GPL-3.0-or-later
//! `gimbal-manager --exit-node …` (gimbal-manager-prompts/M35, EN5): the
//! bar's exit-node tile asks this. No window, no display, no D-Bus: it's
//! handled in `main()` before the application starts, so it never reaches a
//! running Gimbal Manager.
//!
//! - `status`: `{running, current, lan_access, words}` as JSON.
//! - `list`: the same, plus your own devices and Mullvad's countries by
//!   region.
//! - `fastest <CC>`: the fastest server in that country, set as the exit
//!   node; prints `status` with `ms` (or `fallback`).
//! - `off`, `set <ip>`.
//!
//! Failures: exit status 1 and one line in plain words on standard error.

use gm_core::exit_nodes as en;
use gm_system::exit_nodes::{self as sys, Tools};

const USAGE: &str =
    "Use: gimbal-manager --exit-node status | list | fastest <country code> | off | set <address>";

fn print(v: impl serde::Serialize) -> glib::ExitCode {
    match serde_json::to_string(&v) {
        Ok(text) => {
            println!("{text}");
            glib::ExitCode::SUCCESS
        }
        Err(e) => fail(&e.to_string()),
    }
}

fn fail(words: &str) -> glib::ExitCode {
    eprintln!("{words}");
    glib::ExitCode::FAILURE
}

/// The status now, with a time when one is known for the server in use.
fn status_now(t: &Tools, pick: Option<&en::Pick>) -> en::StatusOut {
    let s = sys::status(t);
    let lan = s.as_ref().and_then(|_| sys::lan_access(t));
    let current = s.as_ref().and_then(|s| s.current().cloned());
    let (ms, fb) = match (pick, &current) {
        (Some(p), Some(c)) if p.node.ip == c.ip => (p.ms, p.fallback),
        (_, Some(c)) => (sys::cached_ms(&sys::cache_path(), &c.ip), None),
        _ => (None, None),
    };
    en::status_out(s.as_ref(), lan, ms, fb)
}

/// `args`: what follows `--exit-node`.
pub fn run(args: &[String]) -> glib::ExitCode {
    let t = Tools::default();
    let arg = |i: usize| args.get(i).map(String::as_str);
    match arg(0) {
        Some("status") => print(status_now(&t, None)),
        Some("list") => {
            let s = sys::status(&t);
            let lan = s.as_ref().and_then(|_| sys::lan_access(&t));
            let ms = s
                .as_ref()
                .and_then(|s| s.current())
                .and_then(|c| sys::cached_ms(&sys::cache_path(), &c.ip));
            print(en::list_out(s.as_ref(), lan, ms, None))
        }
        Some("fastest") => match arg(1) {
            Some(code) => match sys::fastest(&t, &sys::cache_path(), code) {
                Ok(p) => print(status_now(&t, Some(&p))),
                Err(e) => fail(&e),
            },
            None => fail(USAGE),
        },
        Some("off") => match sys::set(&t, None) {
            Ok(()) => print(status_now(&t, None)),
            Err(e) => fail(&e),
        },
        Some("set") => match arg(1) {
            Some(ip) => match sys::set(&t, Some(ip)) {
                Ok(()) => print(status_now(&t, None)),
                Err(e) => fail(&e),
            },
            None => fail(USAGE),
        },
        _ => fail(USAGE),
    }
}
