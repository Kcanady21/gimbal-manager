// SPDX-License-Identifier: GPL-3.0-or-later
//! `gm-sandbox`: runs an install command in Gimbal Manager's sandbox from a
//! terminal and prints the review, for the build VM. Not shipped.
//!
//! gm-sandbox [--distro ubuntu|nixos] [--install] [--json] COMMAND
//!   --json prints the run and each line's verdict as one JSON object on
//!   standard output (P6c4), with each shell edit's `kinds` (M44); the
//!   script's own output goes to standard error. `--distro nixos` (or no
//!   --distro) is the system as it is.
//! gm-sandbox --with ATTR ... COMMAND
//!   puts Gimbal OS packages on the run's PATH, as the review's "Try again
//!   with …" does (M48 B2); repeat it.
//! gm-sandbox --trial SECONDS COMMAND
//!   after the install, runs the app it made for SECONDS on a hidden screen
//!   and prints what it connected to and wrote (M50 B).
//! gm-sandbox --answer TEXT ... COMMAND
//!   answers the installer's questions in order (repeat it); a question with
//!   no answer left gets the default (Enter alone) (P6d A7). The answer
//!   `!stop` presses Stop instead (goose's sign-in question).
//! gm-sandbox list
//! gm-sandbox remove ID
//! gm-sandbox choose LINE KIND=VALUE...   (save a choice, P6c3c; KIND is
//!                                         package, library or recipe)
//! gm-sandbox choices
//! gm-sandbox forget LINE
//!
//! The recorded system lines are translated with gimbal-nix's index
//! (GM_SANDBOX_INDEX, default the system's own) and the saved choices.
//!
//! A run that doesn't finish keeps its installer's own log files in
//! GM_SANDBOX_KEEP (default CACHE/kept-logs) and prints the failed line
//! (M42). GIMBAL_SANDBOX_TOOLS=DIR uses another copy of gimbal-nix's
//! build tools than /etc/gimbal/sandbox-tools/bin.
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
        Some("choose") if args.len() > 2 => {
            use gm_core::choices::{Choice, Kind, Pick};
            let mut picks = Vec::new();
            for a in &args[2..] {
                let (kind, value) = a.split_once('=').unwrap_or(("", a));
                let kind = match kind {
                    "package" => Kind::Package,
                    "library" => Kind::Library,
                    "recipe" => Kind::Recipe,
                    _ => {
                        eprintln!("KIND=VALUE, with KIND package, library or recipe");
                        return ExitCode::FAILURE;
                    }
                };
                picks.push(Pick::new(kind, value));
            }
            let result = sb::read_choices(&places).and_then(|mut all| {
                all.upsert(Choice {
                    line: args[1].clone(),
                    picks,
                    from: String::new(),
                    saved: sb::today(),
                });
                sb::write_choices(&places, &all)
            });
            return match result {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("{e}");
                    ExitCode::FAILURE
                }
            };
        }
        Some("choices") => {
            for c in sb::read_choices(&places).unwrap_or_default().choices {
                println!(
                    "{} <- {} (key: {}; {})",
                    gm_core::choices::describe(&c.picks),
                    c.line,
                    c.key(),
                    c.saved
                );
            }
            return ExitCode::SUCCESS;
        }
        Some("forget") if args.len() == 2 => {
            let result = sb::read_choices(&places).and_then(|mut all| {
                let gone = all.forget(&args[1]).is_some();
                sb::write_choices(&places, &all).map(|()| gone)
            });
            return match result {
                Ok(gone) => {
                    println!("{}", if gone { "forgotten" } else { "no such choice" });
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("{e}");
                    ExitCode::FAILURE
                }
            };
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
    let mut as_json = false;
    let mut answers: std::collections::VecDeque<String> = Default::default();
    let mut with: Vec<String> = Vec::new();
    let mut trial_seconds: u64 = 0;
    while let Some(a) = args.first().cloned() {
        match a.as_str() {
            "--distro" if args.len() > 1 => {
                // `nixos` and `this-system` both mean the system as it is
                // (installers see NixOS; the app calls it Gimbal OS).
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
            "--json" => {
                as_json = true;
                args.remove(0);
            }
            "--answer" if args.len() > 1 => {
                answers.push_back(args[1].clone());
                args.drain(..2);
            }
            "--with" if args.len() > 1 => {
                with.push(args[1].clone());
                args.drain(..2);
            }
            "--trial" if args.len() > 1 => {
                trial_seconds = args[1].parse().unwrap_or(gm_system::trial::SECONDS);
                args.drain(..2);
            }
            _ => break,
        }
    }
    let [command] = args.as_slice() else {
        eprintln!("see the usage at the top of examples/gm-sandbox.rs");
        return ExitCode::FAILURE;
    };
    let mut work = match sb::prepare(&places, command, distro) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    let ctx = glib::MainContext::default();
    // M48 B2: packages on the run's PATH, as "Try again with …" adds them.
    for attr in &with {
        match ctx.block_on(gm_system::assistant::package_bins("nix", attr)) {
            Ok(bins) => {
                work.extra_path.extend(bins);
                work.extra_packages.push(attr.clone());
            }
            Err(e) => {
                eprintln!("{e}");
                sb::discard(&places, &work);
                return ExitCode::FAILURE;
            }
        }
    }
    if !with.is_empty() {
        work.round = 2;
    }
    let started = std::time::Instant::now();
    let control: Rc<sb::Control> = Rc::default();
    {
        let c = Rc::downgrade(&control);
        let answers = std::cell::RefCell::new(answers);
        let last = std::cell::RefCell::new((String::new(), 0u32));
        control.on_question(move |q| {
            let (Some(q), Some(c)) = (q, c.upgrade()) else {
                return;
            };
            // The same question again and again: it isn't taking the
            // answer, so stop rather than wait for the time limit.
            {
                let mut last = last.borrow_mut();
                if last.0 == q.text {
                    last.1 += 1;
                } else {
                    *last = (q.text.clone(), 1);
                }
                if last.1 > 8 {
                    eprintln!("  ? {} asked {} times: stopping", q.text, last.1);
                    c.stop();
                    return;
                }
            }
            let reply = answers.borrow_mut().pop_front().unwrap_or_default();
            if reply == "!stop" {
                eprintln!("  ? {} -> Stop", q.text);
                c.stop();
                return;
            }
            eprintln!(
                "  ? {} -> {:?}",
                q.text,
                if q.secret { "(secret)" } else { &reply }
            );
            c.answer(&reply);
        });
    }
    let result = ctx.block_on(sb::run(&work, &places, control.clone(), |l| {
        if as_json {
            eprintln!("  | {l}")
        } else {
            println!("  | {l}")
        }
    }));
    let (ending, output) = match result {
        Ok(r) => r,
        Err(e) => {
            eprintln!("{e}");
            sb::discard(&places, &work);
            return ExitCode::FAILURE;
        }
    };
    // A run that didn't finish (M42 B1, B2): its installer's own logs go to
    // GM_SANDBOX_KEEP (default CACHE/kept-logs), and the failed line is
    // printed, before the sandbox is deleted.
    if ending != gm_core::sandbox::Ending::Finished {
        let dest = std::env::var_os("GM_SANDBOX_KEEP")
            .map(PathBuf::from)
            .unwrap_or_else(|| places.cache.join("kept-logs"));
        let kept = sb::keep_logs(&work, &places, &dest);
        for (path, _) in &kept {
            eprintln!("kept: {}", path.display());
        }
        let texts: Vec<&str> = kept
            .iter()
            .map(|(_, t)| t.as_str())
            .chain([output.as_str()])
            .collect();
        eprintln!(
            "the step that failed said: {}",
            gm_core::failed_run::error_line(texts).unwrap_or_else(|| "(nothing found)".into())
        );
    }
    let mut r = sb::collect(&work, &places, ending, &output);
    r.answers = control.answers();
    if trial_seconds > 0 {
        match gm_system::trial::what_to_start(&work, &places, &r) {
            None => println!("trial: nothing to start"),
            Some(program) => {
                println!("trial: starting {}", program.join(" "));
                let t = ctx.block_on(gm_system::trial::launch(
                    &work,
                    &places,
                    &program,
                    trial_seconds,
                    std::rc::Rc::default(),
                ));
                println!(
                    "trial: ran {} s, quit {}, network {:?}, picture {:?}, failed {:?}, screen {:?}",
                    t.ran_for, t.quit, t.network, t.picture, t.failed, t.no_screen
                );
                let said =
                    std::fs::read_to_string(work.record().join("trial-output")).unwrap_or_default();
                for l in said.lines().take(12) {
                    println!("trial said: {l}");
                }
                for f in &t.new_files {
                    println!("trial wrote: ~/{f}");
                }
                for l in &t.looked_for {
                    println!("trial opened: {l}");
                }
                let raw = std::fs::read_to_string(gm_system::netrec::strace_path(
                    &work.watched(),
                    gm_core::netrec::Phase::Trial,
                ))
                .unwrap_or_default();
                for l in raw
                    .lines()
                    .filter(|l| l.contains("/.ssh") || l.contains("/.gnupg"))
                    .take(8)
                {
                    println!("trial strace: {l}");
                }
                for l in &t.ran {
                    println!("trial ran: {l}");
                }
                r.connections.extend(t.connections);
                r.ran.extend(t.ran);
                r.looked_for.extend(t.looked_for);
                for f in t.new_files {
                    r.copy.push(gm_core::sandbox::Entry {
                        path: f,
                        kind: gm_core::sandbox::EntryKind::File {
                            size: 0,
                            executable: false,
                        },
                    });
                }
                if let Some(p) = &t.picture {
                    let keep = std::env::temp_dir().join("gm-sandbox-trial.png");
                    let _ = std::fs::copy(p, &keep);
                    println!("trial picture kept: {}", keep.display());
                }
            }
        }
    }
    let index_path =
        std::env::var("GM_SANDBOX_INDEX").unwrap_or_else(|_| gm_core::nixindex::PATH.to_string());
    let index =
        gm_core::nixindex::Index::parse(std::fs::read_to_string(index_path).ok().as_deref());
    let choices = sb::read_choices(&places).unwrap_or_default();
    let own = index.recipe_for_command(command).map(|(id, _)| id);
    let translation = gm_core::translate::translate_with(&r.system_lines, &index, &choices, own);
    if as_json {
        let mut v = gm_core::translate::report_json(&r, &translation);
        // What each shell edit's lines were taken for (M44 C2).
        let home = places.home.to_string_lossy().into_owned();
        let commands: Vec<String> = r.commands.iter().map(|c| c.path.clone()).collect();
        let ctx = gm_core::shell_lines::Context {
            home: &home,
            commands: &commands,
            on_path: &[],
        };
        if let Some(edits) = v["shell"].as_array_mut() {
            for (edit, s) in edits.iter_mut().zip(&r.shell) {
                edit["kinds"] = gm_core::shell_lines::parts(&s.lines, &ctx)
                    .iter()
                    .map(|p| p.kind.id())
                    .collect::<Vec<_>>()
                    .into();
            }
        }
        v["seconds"] = started.elapsed().as_secs_f64().into();
        // Which of Gimbal's known links and recipes this command is, by the
        // app's own matching (P6c4's coverage check).
        v["knownAs"] = index
            .for_command(command)
            .map_or(serde_json::Value::Null, |(k, _)| k.into());
        v["recipeFor"] = index
            .recipe_for_command(command)
            .map_or(serde_json::Value::Null, |(k, _)| k.into());
        if install {
            let name = gm_core::sandbox::app_name(&r, command, &sb::menu_names(&work, &r));
            let shell: Vec<bool> = r.shell.iter().map(|_| true).collect();
            v["installed"] = match sb::install(&places, &work, &r, &name, &shell) {
                Ok(app) => serde_json::json!({ "id": app.id, "files": app.files.len() }),
                Err(e) => serde_json::json!({ "error": e }),
            };
        }
        sb::discard(&places, &work);
        println!("{v}");
        return ExitCode::SUCCESS;
    }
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
    for t in &r.not_found {
        println!("not found: {t}");
    }
    for l in &r.asked_lines {
        println!("asked: {l}");
    }
    if r.asked_other_linux {
        println!("asked: another Linux's install line");
    }
    for l in &r.stopped_with {
        println!("stopped with: {l}");
    }
    for h in &r.home_needed {
        println!("needs from the real home: {h}");
    }
    // M50: what it connected to, and the screener's label.
    match &r.network {
        gm_core::sandbox::Network::Recorded => println!("network: recorded"),
        gm_core::sandbox::Network::NotRecorded(why) => println!("network: not recorded ({why})"),
        gm_core::sandbox::Network::Unknown => println!("network: unknown"),
    }
    for c in &r.connections {
        println!(
            "connected: {}:{} x{}{}{}",
            c.host,
            c.port,
            c.count,
            if c.programs.is_empty() {
                String::new()
            } else {
                format!(" by {}", c.programs.join(", "))
            },
            if c.bare { " (no name)" } else { "" }
        );
    }
    let name = gm_core::sandbox::app_name(&r, command, &sb::menu_names(&work, &r));
    let input =
        gm_core::screen::Input::from_report(gm_core::screen::Kind::Command, &name, command, &r);
    let screened = gm_core::screen::check(&input, &gm_core::screen::Known::default());
    println!("label: {}", screened.label.title());
    for reason in &screened.reasons {
        println!("  reason: {}", reason.text);
        for e in &reason.evidence {
            println!("    {e}");
        }
    }
    for (line, verdict) in translation.lines {
        println!("translated: {verdict:?} <- {line}");
    }
    let mut ok = true;
    if install {
        let name = gm_core::sandbox::app_name(&r, command, &sb::menu_names(&work, &r));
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
