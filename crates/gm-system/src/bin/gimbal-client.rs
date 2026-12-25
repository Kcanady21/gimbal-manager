// SPDX-License-Identifier: GPL-3.0-or-later
//! `gimbal-client`: asks gimbald for a system update from a terminal or a
//! timer (gimbal-manager-prompts/P5e-system-updates.md, S2, S5). gimbal-nix's
//! `gimbal update` and `gimbal apply` call it, and the nightly prepare timer
//! runs `gimbal-client prepare` as root. Polkit asks for the password (D7);
//! nothing here runs a rebuild itself.
//!
//! gimbal-client update [--keep-kernel] [--mark-good | --no-mark]
//! gimbal-client apply
//! gimbal-client prepare
//! gimbal-client back [--list | --good | GENERATION]
//! gimbal-client good [GENERATION | --remove GENERATION]
//! gimbal-client finish-restore
//! gimbal-client boot-names
//! gimbal-client mango-socket
//!
//! `back` goes back to the previous system (H1, H9): from a text console
//! too, for a system whose desktop doesn't start. `--list` prints the
//! systems still kept, as Settings → History shows them. `--good` goes back
//! to the newest one marked as known good.
//!
//! `good` marks the system you have now as known good, or the one named
//! (M55): it stays in History and the boot menu until the mark is removed.
//! In a terminal, `update` first asks whether to mark the system you have
//! now; `--mark-good` and `--no-mark` answer that, and without a terminal it
//! isn't asked.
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
    /// Every system still kept, the marked ones too.
    gens: Vec<generations::Generation>,
    current: u32,
    records: std::collections::BTreeMap<u32, generations::Record>,
    marks: Vec<generations::Mark>,
    /// The system you have now (M55 KG4).
    have: Option<generations::Having>,
}

impl Systems {
    /// When system `n` was made; a go-back's is the system's it went back to.
    fn date(&self, n: u32) -> String {
        let told = generations::told_by(n, &self.gens, &self.records);
        self.own_date(told)
    }

    fn own_date(&self, n: u32) -> String {
        let link = self.gens.iter().find(|g| g.number == n).map(|g| g.time);
        let time = self.records.get(&n).map(|r| r.time).or(link);
        time.map_or_else(|| "date unknown".into(), when)
    }
}

/// A folder of the system, somewhere else in a test
/// (`GIMBAL_CLIENT_ROOT`): it only reads there, and what changes goes
/// through gimbald, which has its own.
fn place(path: &str) -> std::path::PathBuf {
    match std::env::var_os("GIMBAL_CLIENT_ROOT") {
        Some(root) => std::path::Path::new(&root).join(path.trim_start_matches('/')),
        None => path.into(),
    }
}

fn systems() -> Result<Systems, String> {
    let profile = place(generations::PROFILE);
    let current = generations::current(&profile).ok_or("Couldn't tell which system is in use.")?;
    let marks = generations::marks(&profile);
    let gens = generations::kept(&profile);
    let booted = generations::system_of(&place(generations::BOOTED));
    let running = generations::system_of(&place(generations::CURRENT));
    let restart = match (&booted, &running) {
        (Some(b), Some(r)) => generations::other_linux(b, r),
        _ => false,
    };
    Ok(Systems {
        have: generations::having(
            &gens,
            Some(current),
            booted.as_deref(),
            running.as_deref(),
            restart,
        ),
        records: generations::records(&place(generations::STATE_DIR).join(generations::RECORDS)),
        gens,
        current,
        marks,
    })
}

/// Prints the systems; stops quietly when the reader goes away (`| head`).
fn list_systems(s: &Systems) {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    for g in s.gens.iter().rev() {
        let r = s.records.get(&g.number);
        let in_use = if g.number == s.current {
            "  (in use)"
        } else {
            ""
        };
        let good = if generations::marked(&s.marks, &g.system).is_some() {
            "  (known good)"
        } else {
            ""
        };
        let mut text = format!("{:>4}  {}{in_use}{good}\n", g.number, s.own_date(g.number));
        match r.filter(|r| !r.what.is_empty()) {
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

/// The mark an update makes first (M55 KG3): the system's number and the
/// mark that gives way. `answer` is `--mark-good` or `--no-mark`; without
/// one it asks, but only in a terminal.
fn mark_first(answer: Option<bool>) -> Result<Option<(u32, Option<u32>)>, String> {
    use std::io::{BufRead, IsTerminal, Write};
    let asks =
        answer.is_none() && std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    if answer == Some(false) || (answer.is_none() && !asks) {
        return Ok(None);
    }
    let s = systems()?;
    let (system, instead) = match generations::offer(&s.gens, &s.marks, s.have) {
        generations::Offer::Already => {
            println!("The system you have now is marked as known good.");
            return Ok(None);
        }
        // Said when it was asked for; an update goes on without it.
        generations::Offer::NotKept if answer.is_some() => {
            return Err(NOT_KEPT.into());
        }
        generations::Offer::NotKept => return Ok(None),
        generations::Offer::Mark { system, instead } => (system, instead),
    };
    say_which(&s, system, instead);
    if asks {
        println!("A system marked as known good stays in the boot menu until you remove the mark.");
        print!("Mark the system you have now as known good first? [y/N] ");
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        let _ = std::io::stdin().lock().read_line(&mut line);
        if !matches!(line.trim().to_lowercase().as_str(), "y" | "yes") {
            return Ok(None);
        }
    }
    Ok(Some((system.number(), instead)))
}

const NOT_KEPT: &str =
    "The system you have now isn't in History any more, so it can't be marked as known good.";

/// What isn't plain from the question: a system that isn't the one in use,
/// and the mark that gives way.
fn say_which(s: &Systems, system: generations::Having, instead: Option<u32>) {
    if let generations::Having::Started(n) = system {
        println!("{}", generations::started_words(&s.date(n)));
    }
    if let Some(old) = instead.and_then(|n| s.marks.iter().find(|m| m.number == n)) {
        let own = generations::list(&place(generations::PROFILE));
        println!(
            "{}",
            generations::gives_way_words(&s.date(old.number), !generations::only_marked(&own, old))
        );
    }
}

/// `good` (M55): the system, whether to mark it, and the mark that gives way.
fn good(args: &[&str]) -> Result<(u32, bool, Option<u32>), String> {
    let s = systems()?;
    let number = |n: &str| {
        n.parse::<u32>()
            .ok()
            .filter(|n| s.gens.iter().any(|g| g.number == *n))
            .ok_or_else(|| format!("There's no system {n} (see gimbal back --list)."))
    };
    match args {
        ["--remove", n] => Ok((number(n)?, false, None)),
        [n] => {
            let n = number(n)?;
            let system = generations::Having::InUse(n);
            let instead = match generations::offer(&s.gens, &s.marks, Some(system)) {
                generations::Offer::Mark { instead, .. } => instead,
                _ => None,
            };
            say_which(&s, system, instead);
            Ok((n, true, instead))
        }
        _ => match generations::offer(&s.gens, &s.marks, s.have) {
            generations::Offer::NotKept => Err(NOT_KEPT.into()),
            // gimbald says so.
            generations::Offer::Already => Ok((s.have.map_or(0, |h| h.number()), true, None)),
            generations::Offer::Mark { system, instead } => {
                say_which(&s, system, instead);
                Ok((system.number(), true, instead))
            }
        },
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
        ["update", flags @ ..]
            if flags
                .iter()
                .all(|f| ["--keep-kernel", "--mark-good", "--no-mark"].contains(f))
                && !(flags.contains(&"--mark-good") && flags.contains(&"--no-mark")) =>
        {
            let answer = if flags.contains(&"--mark-good") {
                Some(true)
            } else {
                flags.contains(&"--no-mark").then_some(false)
            };
            if let Some((n, instead)) = mark_first(answer)? {
                let marked = client.set_known_good(n, true, instead, show).await?;
                if !marked.ok {
                    eprintln!("{} Gimbal OS wasn't updated.", marked.message);
                    return Ok(ExitCode::FAILURE);
                }
                println!("{}", marked.message);
            }
            client
                .update(flags.contains(&"--keep-kernel"), show)
                .await?
        }
        ["good"] | ["good", "--remove", _] => {
            let (n, on, instead) = good(&a[1..])?;
            client.set_known_good(n, on, instead, show).await?
        }
        ["good", n] if !n.starts_with('-') => {
            let (n, on, instead) = good(&a[1..])?;
            client.set_known_good(n, on, instead, show).await?
        }
        ["apply"] => client.apply(show).await?,
        ["prepare"] => client.prepare(show).await?,
        ["back"] | ["back", _] => {
            let s = systems()?;
            let target = match a.get(1) {
                Some(&"--good") => match generations::newest_marked(&s.gens, s.current, &s.marks) {
                    Some(n) => n,
                    None if s.marks.is_empty() => {
                        return Err("No system is marked as known good.".into());
                    }
                    None => {
                        return Err("The system in use is the one marked as known good.".into());
                    }
                },
                Some(n) => n.parse::<u32>().map_err(|_| {
                    format!("{n} isn't a system's number (see gimbal back --list).")
                })?,
                None => generations::previous(&s.gens, s.current, &s.records)
                    .ok_or("There's no earlier system to go back to.")?,
            };
            if s.gens.iter().any(|g| g.number == target) {
                println!(
                    "Going back to the system from {} (number {target}).",
                    s.own_date(target)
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
                "usage: gimbal-client update [--keep-kernel] [--mark-good | --no-mark] | apply | prepare | back [--list | --good | GENERATION] | good [GENERATION | --remove GENERATION] | finish-restore | boot-names | mango-socket"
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
