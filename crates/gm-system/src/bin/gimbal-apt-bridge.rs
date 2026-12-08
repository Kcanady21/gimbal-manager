// SPDX-License-Identifier: GPL-3.0-or-later
//! `gimbal-apt-bridge` (gimbal-manager-prompts/M30-apt-bridge.md):
//!
//! - `gimbal-apt-bridge run APP -- PROGRAM ARGS…` starts PROGRAM in the
//!   bridge's view (gm-system `aptbridge`): it sees Ubuntu and Gimbal's
//!   stand-ins for apt-get, dpkg, dpkg-query and pkexec. APP must be in
//!   gimbal-nix's bridge list (`aptBridge` in the index).
//! - `gimbal-apt-bridge stand-in NAME ARGS…` is a stand-in, run by the
//!   view's `/usr/bin/NAME`. Its answers are gm-core `aptbridge`'s:
//!   installs go to gimbald's `InstallMany` marked with APP (one password,
//!   one rebuild), removals only for APP's own packages, and `dpkg-query`
//!   answers from `apps.json`. Anything else is refused, never guessed.
//!
//! Tests point it elsewhere: `GIMBAL_APT_BRIDGE_APPS` (apps.json) and
//! `GIMBAL_APT_BRIDGE_INDEX` (the index).

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use gm_core::aptbridge::{self as ab, Call};
use gm_system::{Client, Event};

fn apps_path() -> PathBuf {
    std::env::var_os("GIMBAL_APT_BRIDGE_APPS")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/etc/nixos").join(gm_core::apps::FILE_NAME))
}

fn index() -> gm_core::nixindex::Index {
    let path = std::env::var_os("GIMBAL_APT_BRIDGE_INDEX")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(gm_core::nixindex::PATH));
    gm_core::nixindex::Index::parse(std::fs::read_to_string(path).ok().as_deref())
}

fn apps() -> gm_core::apps::Apps {
    gm_core::apps::Apps::parse(std::fs::read_to_string(apps_path()).ok().as_deref())
        .unwrap_or_default()
}

fn code(c: i32) -> ExitCode {
    ExitCode::from(c.clamp(0, 255) as u8)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("run") => run(&args[1..]),
        Some("stand-in") if args.len() >= 2 => {
            let c = stand_in(&args[1], &args[2..]);
            log_call(&args[1..], c);
            code(c)
        }
        _ => {
            eprintln!(
                "usage: gimbal-apt-bridge run APP -- PROGRAM [ARGS…]\n       gimbal-apt-bridge stand-in NAME [ARGS…]"
            );
            ExitCode::from(2)
        }
    }
}

fn run(args: &[String]) -> ExitCode {
    let (Some(app), Some("--")) = (args.first(), args.get(1).map(String::as_str)) else {
        eprintln!("usage: gimbal-apt-bridge run APP -- PROGRAM [ARGS…]");
        return ExitCode::from(2);
    };
    let program = &args[2..];
    if program.is_empty() {
        eprintln!("gimbal-apt-bridge: no program to run");
        return ExitCode::from(2);
    }
    let index = index();
    let Some(bridged) = index.apt_bridge.get(app) else {
        eprintln!("gimbal-apt-bridge: “{app}” isn't on Gimbal's bridge list");
        return ExitCode::from(2);
    };
    // Gimbal's package builds bubblewrap's path in (the flake's
    // GIMBAL_BWRAP), since this program isn't wrapped: the wrapper's GTK
    // settings would reach the launcher.
    let built_in = option_env!("GIMBAL_BWRAP")
        .map(PathBuf::from)
        .filter(|p| p.exists());
    let Some(bwrap) = built_in.or_else(|| gm_system::sandbox::system_program("bwrap")) else {
        eprintln!("gimbal-apt-bridge: bubblewrap isn't installed");
        return ExitCode::from(1);
    };
    let me = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("gimbal-apt-bridge: {e}");
            return ExitCode::from(1);
        }
    };
    let dir = gm_system::aptbridge::view_dir(app);
    let env = std::fs::canonicalize("/usr/bin/env").ok();
    let os = match gm_system::aptbridge::write_view(&dir, &me, app, env.as_deref()) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("gimbal-apt-bridge: {e}");
            return ExitCode::from(1);
        }
    };
    // The app's own programs where Ubuntu has them (gimbal-nix lists them
    // beside the bridged program).
    if let Some(usr_bin) = gm_system::aptbridge::package_usr_bin(Path::new(&program[0]))
        && let Err(e) = gm_system::aptbridge::sync_programs(&dir, &usr_bin)
    {
        eprintln!("gimbal-apt-bridge: {e}");
    }
    let os_target = std::fs::canonicalize("/etc/os-release")
        .or_else(|_| std::fs::canonicalize("/usr/lib/os-release"))
        .unwrap_or_else(|_| PathBuf::from("/etc/os-release"));
    let path = std::env::var("PATH").unwrap_or_default();
    let a = gm_system::aptbridge::view_args(&dir.join("bin"), &os, &os_target, &path, app, program);

    // The launcher's autostart entry names the file it runs as; point it
    // back through the bridge before and after it runs (AB2).
    let autostart = glib::user_config_dir().join("autostart");
    let store = gm_system::aptbridge::store_dir(Path::new(&program[0]))
        .unwrap_or_else(|| PathBuf::from("/nix/store/-"));
    let in_view: Vec<PathBuf> = bridged
        .programs_or(app)
        .iter()
        .map(|p| Path::new("/usr/bin").join(p))
        .collect();
    gm_system::aptbridge::fix_autostart(&autostart, &store, &in_view, app);
    let status = std::process::Command::new(&bwrap).args(&a).status();
    gm_system::aptbridge::fix_autostart(&autostart, &store, &in_view, app);
    match status {
        Ok(s) => code(s.code().unwrap_or(1)),
        Err(e) => {
            eprintln!("gimbal-apt-bridge: couldn't start bubblewrap: {e}");
            ExitCode::from(1)
        }
    }
}

/// Each call the app made, for finding out what it asks (`calls.log` in
/// the bridge's folder): the time, the command and its exit code.
fn log_call(argv: &[String], code: i32) {
    use std::io::Write;
    let app = std::env::var("GIMBAL_APT_BRIDGE").unwrap_or_default();
    if app.is_empty() || app.contains('/') {
        return;
    }
    let path = gm_system::aptbridge::view_dir(&app).join("calls.log");
    let time = glib::DateTime::now_local()
        .and_then(|t| t.format("%F %T"))
        .map(|t| t.to_string())
        .unwrap_or_default();
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let line = argv.join(" ").replace('\n', "\\n");
        let _ = writeln!(f, "{time} {line} -> {code}");
    }
}

/// One stand-in call; returns its exit code.
fn stand_in(name: &str, args: &[String]) -> i32 {
    let app = std::env::var("GIMBAL_APT_BRIDGE").unwrap_or_default();
    match ab::parse(name, args) {
        Call::Refused(why) => {
            eprintln!("{why}");
            ab::EXIT_ERROR
        }
        Call::Pkexec(argv) => {
            // Only the view's own stand-ins: gimbald asks polkit itself.
            let p = Path::new(&argv[0]);
            let inner = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if p.parent() != Some(Path::new("/usr/bin"))
                || !ab::STAND_INS.contains(&inner)
                || inner == "pkexec"
            {
                eprintln!("Gimbal's apt bridge only runs its own apt and dpkg");
                return ab::EXIT_REFUSED;
            }
            stand_in(inner, &argv[1..])
        }
        Call::Show { format, packages } => match ab::show(&apps(), &format, &packages) {
            Ok((out, c)) => {
                print!("{out}");
                if c != 0 {
                    for p in &packages {
                        if apps().deb(p.split(':').next().unwrap_or(p)).is_none() {
                            eprintln!("dpkg-query: no packages found matching {p}");
                        }
                    }
                }
                c
            }
            Err(e) => {
                eprintln!("dpkg-query (Gimbal's apt bridge): {e}");
                ab::EXIT_ERROR
            }
        },
        Call::Search(paths) => {
            let a = apps();
            let mut found = false;
            for p in &paths {
                // The view's copy of one of the app's own programs counts as
                // the package file it was copied from.
                let copy = p.strip_prefix("/usr/bin/").and_then(|n| {
                    gm_system::aptbridge::copied_from(&gm_system::aptbridge::view_dir(&app), n)
                });
                let real = copy
                    .map(|c| c.display().to_string())
                    .or_else(|| {
                        std::fs::canonicalize(p)
                            .ok()
                            .map(|r| r.display().to_string())
                    })
                    .unwrap_or_else(|| p.clone());
                match ab::owner(&a, &real) {
                    Some(d) => {
                        found = true;
                        println!("{}: {p}", d.id);
                    }
                    None => eprint!("{}", ab::not_found(p)),
                }
            }
            if found { 0 } else { 1 }
        }
        Call::Install(files) => install(&app, &files),
        Call::Remove(packages) => remove(&app, &packages),
    }
}

fn block<T>(f: impl std::future::Future<Output = T>) -> T {
    let ctx = glib::MainContext::new();
    ctx.with_thread_default(|| ctx.block_on(f))
        .expect("a fresh main context")
}

fn print_event(e: Event) {
    match e {
        Event::Log(l) => println!("{l}"),
        Event::Progress(_, stage) if !stage.is_empty() => println!("{stage}"),
        Event::Progress(..) => {}
    }
}

fn install(app: &str, files: &[String]) -> i32 {
    let index = index();
    let Some(bridged) = index.apt_bridge.get(app) else {
        eprintln!("Gimbal's apt bridge: “{app}” isn't on the bridge list");
        return ab::EXIT_ERROR;
    };
    let mut list = Vec::new();
    for f in files {
        let path = std::fs::canonicalize(f).unwrap_or_else(|_| PathBuf::from(f));
        let url = ab::asset_url(bridged, f).unwrap_or_default();
        println!(
            "Unpacking {} …",
            path.file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default()
        );
        list.push((path, "deb".to_string(), url));
    }
    let outcome = block(async {
        let c = Client::system().await?;
        c.install_many(&[], &list, app, print_event).await
    });
    match outcome {
        Ok(o) if o.ok => {
            println!("{}", o.message);
            // The app may have updated itself: the view's copies of its
            // programs come from the package now installed, so a restart
            // starts the new version.
            let programs = bridged.programs_or(app);
            if let Some(usr_bin) = gm_system::aptbridge::installed_usr_bin(
                Path::new("/run/current-system/sw/bin"),
                &programs,
            ) && let Err(e) =
                gm_system::aptbridge::sync_programs(&gm_system::aptbridge::view_dir(app), &usr_bin)
            {
                eprintln!("W: {e}");
            }
            0
        }
        Ok(o) => {
            eprintln!("E: {}", o.message);
            if ab::cancelled(&o.message) {
                ab::EXIT_CANCELLED
            } else {
                ab::EXIT_ERROR
            }
        }
        Err(e) => {
            eprintln!("E: {e}");
            if ab::cancelled(&e) {
                ab::EXIT_CANCELLED
            } else {
                ab::EXIT_ERROR
            }
        }
    }
}

fn remove(app: &str, packages: &[String]) -> i32 {
    let a = apps();
    let ids = match ab::removable(&a, app, packages) {
        Ok(ids) => ids,
        Err(e) => {
            eprintln!("E: {e}");
            return ab::EXIT_ERROR;
        }
    };
    for id in ids {
        println!("Removing {id} …");
        let outcome = block(async {
            let c = Client::system().await?;
            c.remove(id, print_event).await
        });
        match outcome {
            Ok(o) if o.ok => println!("{}", o.message),
            Ok(o) => {
                eprintln!("E: {}", o.message);
                return if ab::cancelled(&o.message) {
                    ab::EXIT_CANCELLED
                } else {
                    ab::EXIT_ERROR
                };
            }
            Err(e) => {
                eprintln!("E: {e}");
                return if ab::cancelled(&e) {
                    ab::EXIT_CANCELLED
                } else {
                    ab::EXIT_ERROR
                };
            }
        }
    }
    0
}
