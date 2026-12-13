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
//! gimbal-client back [--list | GENERATION]
//! gimbal-client finish-restore
//! gimbal-client boot-names
//! gimbal-client mango-socket
//!
//! `back` goes back to the previous system (H1, H9): from a text console
//! too, for a system whose desktop doesn't start. `--list` prints the
//! systems still kept, as Settings → History shows them.
//!
//! `finish-restore` (M24 ER9) puts a staged restore in place: gimbald's
//! NixOS module runs it as each person at start, before Home Manager, logind
//! and the login screen, when a restore is waiting. It never runs while the
//! person's own systemd is up (a later switch could start the unit): the
//! files would change under a running session.
//!
//! `boot-names` (M27 BM6) puts plain names in the boot menu: gimbal-nix's
//! Limine hook runs it as root right after every bootloader install. It
//! changes only the earlier systems' titles, comments and heading in
//! `/boot/limine/limine.conf`.
//!
//! `mango-socket` (M43) prints the IPC socket of the Mango this program's
//! Wayland connection goes to (never a test copy), for scripts such as
//! gimbal-nix's `gimbal-mirror` that run as user services without
//! `MANGO_INSTANCE_SIGNATURE`. A shell can't find it itself: the desktop's
//! Mango hides its process from `ss` (H19's capability). Exit 1, nothing
//! printed, when there's no Mango to ask.
//!
//! Exit status: 0 done, 1 failed, 3 the kernel guard stopped the update.
//! With GM_APPS_SESSION=1 it talks to a test gimbald on the session bus.

use std::process::ExitCode;

use gm_core::generations;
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

/// "Dec 5, 14:02".
fn when(seconds: i64) -> String {
    glib::DateTime::from_unix_local(seconds)
        .ok()
        .and_then(|d| d.format("%b %-d, %H:%M").ok())
        .map(|s| s.to_string())
        .unwrap_or_else(|| "date unknown".into())
}

struct Systems {
    gens: Vec<generations::Generation>,
    current: u32,
    records: std::collections::BTreeMap<u32, generations::Record>,
}

fn systems() -> Result<Systems, String> {
    let profile = std::path::Path::new(generations::PROFILE);
    let current = generations::current(profile).ok_or("Couldn't tell which system is in use.")?;
    Ok(Systems {
        gens: generations::list(profile),
        current,
        records: generations::records(
            &std::path::Path::new(generations::STATE_DIR).join(generations::RECORDS),
        ),
    })
}

/// Prints the systems; stops quietly when the reader goes away (`| head`).
fn list_systems(s: &Systems) {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    for g in s.gens.iter().rev() {
        let r = s.records.get(&g.number);
        let mark = if g.number == s.current {
            "  (in use)"
        } else {
            ""
        };
        let mut text = format!(
            "{:>4}  {}{mark}\n",
            g.number,
            when(r.map_or(g.time, |r| r.time))
        );
        match r {
            Some(r) => {
                for w in &r.what {
                    text.push_str(&format!("        {w}\n"));
                }
            }
            None => text.push_str("        Not recorded\n"),
        }
        if out.write_all(text.as_bytes()).is_err() {
            return;
        }
    }
}

/// The caller's uid, from `/proc/self/status`.
fn my_uid() -> Option<u32> {
    std::fs::read_to_string("/proc/self/status")
        .ok()?
        .lines()
        .find_map(|l| l.strip_prefix("Uid:"))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

fn finish_restore() -> ExitCode {
    let Some(home) = std::env::var_os("HOME").map(std::path::PathBuf::from) else {
        eprintln!("gimbal: no home folder");
        return ExitCode::FAILURE;
    };
    if let Some(uid) = my_uid()
        && std::path::Path::new(&format!("/run/user/{uid}/systemd")).exists()
    {
        println!("A session is running; the restore waits for the next restart.");
        return ExitCode::SUCCESS;
    }
    match gm_system::restore::finish_restore(&home) {
        Ok(Some(r)) => {
            println!(
                "Restored {} items ({} replaced items kept in {}/replaced).",
                r.restored.len(),
                r.replaced.len(),
                gm_core::restore::DIR
            );
            ExitCode::SUCCESS
        }
        Ok(None) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("gimbal: {e}");
            ExitCode::FAILURE
        }
    }
}

async fn run(args: &[String]) -> Result<ExitCode, String> {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    if let ["finish-restore"] = a.as_slice() {
        return Ok(finish_restore());
    }
    if let ["boot-names"] = a.as_slice() {
        return Ok(boot_names());
    }
    if let ["mango-socket"] = a.as_slice() {
        return Ok(match gm_core::mango::socket() {
            Some(sock) => {
                println!("{sock}");
                ExitCode::SUCCESS
            }
            None => ExitCode::FAILURE,
        });
    }
    if let ["back", "--list"] = a.as_slice() {
        list_systems(&systems()?);
        return Ok(ExitCode::SUCCESS);
    }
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
        ["back"] | ["back", _] => {
            let s = systems()?;
            let target = match a.get(1) {
                Some(n) => n.parse::<u32>().map_err(|_| {
                    format!("{n} isn't a system's number (see gimbal back --list).")
                })?,
                None => generations::previous(&s.gens, s.current, &s.records)
                    .ok_or("There's no earlier system to go back to.")?,
            };
            if let Some(g) = s.gens.iter().find(|g| g.number == target) {
                let r = s.records.get(&target);
                println!(
                    "Going back to the system from {} (number {target}).",
                    when(r.map_or(g.time, |r| r.time))
                );
                let undone = generations::undone(&s.gens, &s.records, target, s.current);
                if !undone.is_empty() {
                    println!("This undoes:");
                    for line in undone {
                        println!("    {line}");
                    }
                }
            }
            client.go_back(target, show).await?
        }
        _ => {
            eprintln!(
                "usage: gimbal-client update [--keep-kernel] | apply | prepare | back [--list | GENERATION] | finish-restore | boot-names | mango-socket"
            );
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
        } else if outcome
            .message
            .starts_with(gm_core::sysupdate::SPACE_MESSAGE_START)
        {
            eprintln!(
                "To free space: Gimbal Manager → Settings → Storage (gimbal-manager --storage)"
            );
            Ok(ExitCode::FAILURE)
        } else {
            Ok(ExitCode::FAILURE)
        }
    }
}

/// "Dec 8 08:25" for the boot menu (M27 BM4), in the system's time zone.
fn menu_date(seconds: i64) -> String {
    glib::DateTime::from_unix_local(seconds)
        .ok()
        .and_then(|d| d.format("%b %-d %H:%M").ok())
        .map(|s| s.to_string())
        .unwrap_or_else(|| "Date unknown".into())
}

/// `boot-names` (M27 BM6): the menu renamed from the profile and gimbald's
/// records. Never fails the install that called it in a way that matters:
/// the hook ignores the status, and the menu keeps nixpkgs' names.
fn boot_names() -> ExitCode {
    let records = std::path::Path::new(generations::STATE_DIR).join(generations::RECORDS);
    match gm_core::bootmenu::apply(
        std::path::Path::new(gm_core::bootmenu::CONF),
        std::path::Path::new(generations::PROFILE),
        &records,
        &menu_date,
    ) {
        Ok(_) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("gimbal: the boot menu keeps its numbers: {e}");
            ExitCode::FAILURE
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
