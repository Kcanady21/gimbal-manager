// SPDX-License-Identifier: GPL-3.0-or-later
//! `gm-sandbox`: runs an install command in Gimbal Manager's sandbox from a
//! terminal and prints the review, for the build VM. Not shipped.
//!
//! gm-sandbox [--distro ubuntu] [--install] COMMAND
//! gm-sandbox list
//! gm-sandbox remove ID
//!
//! The recorded system lines are translated with gimbal-nix's index
//! (GM_SANDBOX_INDEX, default the system's own).
//!
//! GM_SANDBOX_ROOT=DIR puts the home folder, the record and the runs under
//! DIR (DIR/home must exist); without it they're the user's own.

use std::path::PathBuf;
use std::process::ExitCode;
use std::rc::Rc;

use gm_core::sandbox::Distro;
use gm_system::sandbox::{self as sb, Places};

fn places() -> Places {
    match std::env::var_os("GM_SANDBOX_ROOT") {
        Some(root) => {
            let root = PathBuf::from(root);
            Places {
                home: root.join("home"),
                data: root.join("data"),
                cache: root.join("cache"),
            }
        }
        None => Places::user(),
    }
}

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let places = places();
    match args.first().map(String::as_str) {
        Some("list") => {
            for a in sb::read_record(&places).unwrap_or_default().apps {
                println!(
                    "{} ({}): {} files, {:?}",
                    a.id,
                    a.name,
                    a.files.len(),
                    a.shell
                );
            }
            for (name, file) in
                sb::found_in_home(&places, &sb::read_record(&places).unwrap_or_default())
            {
                println!("found: {name} ({file})");
            }
            return ExitCode::SUCCESS;
        }
        Some("remove") if args.len() == 2 => {
            return match sb::remove(&places, &args[1]) {
                Ok(a) => {
                    println!("removed {} ({} files)", a.name, a.files.len());
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("{e}");
                    ExitCode::FAILURE
                }
            };
        }
        _ => {}
    }
    let mut distro = Distro::ThisSystem;
    let mut install = false;
    while let Some(a) = args.first().cloned() {
        match a.as_str() {
            "--distro" if args.len() > 1 => {
                distro = match args[1].as_str() {
                    "ubuntu" => Distro::Ubuntu,
                    _ => Distro::ThisSystem,
                };
                args.drain(..2);
            }
            "--install" => {
                install = true;
                args.remove(0);
            }
            _ => break,
        }
    }
    let [command] = args.as_slice() else {
        eprintln!("see the usage at the top of examples/gm-sandbox.rs");
        return ExitCode::FAILURE;
    };
    let work = match sb::prepare(&places, command, distro) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    let ctx = glib::MainContext::default();
    let started = std::time::Instant::now();
    let result = ctx.block_on(sb::run(&work, &places, Rc::default(), |l| {
        println!("  | {l}")
    }));
    let (ending, output) = match result {
        Ok(r) => r,
        Err(e) => {
            eprintln!("{e}");
            sb::discard(&places, &work);
            return ExitCode::FAILURE;
        }
    };
    let r = sb::collect(&work, &places, ending, &output);
    println!(
        "== {:?} in {:.1} s, shown {}",
        r.ending,
        started.elapsed().as_secs_f64(),
        r.distro.label()
    );
    for d in &r.downloads {
        println!(
            "download: {} -> {} ({} bytes kept)",
            d.url,
            d.to,
            d.capture.len()
        );
    }
    for c in &r.commands {
        println!("command: {} (~/{})", c.name, c.path);
    }
    for m in &r.menu_entries {
        println!("menu entry: ~/{m}");
    }
    for g in &r.groups {
        println!(
            "files: ~/{} ({} files, {})",
            g.folder,
            g.files,
            gm_core::sandbox::human_size(g.bytes)
        );
    }
    println!("temporary: {}", r.temporary);
    for s in &r.shell {
        println!("shell ~/{}: {:?}", s.file, s.lines);
    }
    for p in &r.replaces {
        println!("replaces: ~/{p}");
    }
    for l in &r.looked_for {
        println!("checked: {l}");
    }
    for l in &r.system_lines {
        println!("needs the system: {l}");
    }
    for m in &r.missing {
        println!("missing: {m}");
    }
    for o in &r.outside {
        println!("outside: {o}");
    }
    let index_path =
        std::env::var("GM_SANDBOX_INDEX").unwrap_or_else(|_| gm_core::nixindex::PATH.to_string());
    let index =
        gm_core::nixindex::Index::parse(std::fs::read_to_string(index_path).ok().as_deref());
    for (line, verdict) in gm_core::translate::translate(&r.system_lines, &index).lines {
        println!("translated: {verdict:?} <- {line}");
    }
    let mut ok = true;
    if install {
        let link = gm_core::command::parse(command)
            .urls
            .first()
            .cloned()
            .unwrap_or_default();
        let name = gm_core::sandbox::app_name(&r, &link);
        let shell: Vec<bool> = r.shell.iter().map(|_| true).collect();
        match sb::install(&places, &work, &r, &name, &shell) {
            Ok(app) => println!(
                "installed {} ({} files, {} folders)",
                app.id,
                app.files.len(),
                app.dirs.len()
            ),
            Err(e) => {
                eprintln!("{e}");
                ok = false;
            }
        }
    }
    sb::discard(&places, &work);
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
