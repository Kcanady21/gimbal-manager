// SPDX-License-Identifier: GPL-3.0-or-later
//! `gm-assistant`: the assistant's lookup and request from a terminal, for
//! the build VM. Not shipped.
//!
//! gm-assistant search WORD        packages in the system's nixpkgs
//! gm-assistant check ATTR         exists, free, not broken?
//! gm-assistant ask SETTINGS LINE...
//!     asks the provider in the settings file (assistant.json form) about
//!     the lines; the key comes from the keyring, as in the app.
//! gm-assistant ask-full SETTINGS INDEX LINES-FILE [SCRIPT-FILE]
//!     what the review does: look the lines' packages up, ask, then check
//!     every recipe and package the answer names. INDEX is gimbal-nix's
//!     nixpkgs-apps.json (for the recipes).

use std::path::Path;
use std::process::ExitCode;

use gm_core::assistant;
use gm_system::assistant::{self as asst, Keyring};

async fn main_async(args: Vec<String>) -> Result<(), String> {
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["search", word] => {
            for c in asst::search("nix", word, 6).await? {
                println!("{} {} — {}", c.attr, c.version, c.description);
            }
        }
        ["check", attr] => println!("{:?}", asst::check("nix", attr).await?),
        ["ask", settings, lines @ ..] => {
            let settings = asst::load_settings(Path::new(settings));
            let key = Keyring::SecretService.load(settings.provider).await;
            let lines: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
            let message = assistant::user_message(&lines, &[], &[], &[], &[], "");
            let scratch = std::env::temp_dir().join("gm-assistant");
            let answer = asst::ask(&settings, key.as_deref(), &message, &scratch).await?;
            for e in answer.entries {
                println!("{:?} {} <- {} ({})", e.action, e.value, e.line, e.why);
            }
        }
        ["ask-full", settings, index, lines, rest @ ..] => {
            let settings = asst::load_settings(Path::new(settings));
            let index =
                gm_core::nixindex::Index::parse(std::fs::read_to_string(index).ok().as_deref());
            let lines: Vec<String> = std::fs::read_to_string(lines)
                .map_err(|e| e.to_string())?
                .lines()
                .filter(|l| !l.trim().is_empty())
                .map(str::to_string)
                .collect();
            let script = rest
                .first()
                .and_then(|f| std::fs::read_to_string(f).ok())
                .unwrap_or_default();
            let started = std::time::Instant::now();
            let mut lookups = Vec::new();
            for line in &lines {
                for deb in assistant::apt_packages(line) {
                    let mut candidates: Vec<assistant::Candidate> = Vec::new();
                    for word in assistant::search_terms(&deb).iter().take(6) {
                        for c in asst::search("nix", word, 3).await.unwrap_or_default() {
                            if candidates.len() < 10 && !candidates.iter().any(|x| x.attr == c.attr)
                            {
                                candidates.push(c);
                            }
                        }
                    }
                    println!(
                        "lookup {deb}: {}",
                        candidates
                            .iter()
                            .map(|c| c.attr.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    );
                    let looks_like = if assistant::looks_like_library(&deb) {
                        "library".to_string()
                    } else {
                        String::new()
                    };
                    lookups.push(assistant::Lookup {
                        term: deb,
                        candidates,
                        looks_like,
                    });
                }
            }
            println!("lookups took {:.1} s", started.elapsed().as_secs_f64());
            let recipes: Vec<(String, String)> = index
                .recipes
                .iter()
                .map(|(id, r)| (id.clone(), r.name.clone()))
                .collect();
            let message = assistant::user_message(&lines, &recipes, &lookups, &[], &[], &script);
            println!("request: {} characters", message.len());
            let key = Keyring::SecretService.load(settings.provider).await;
            let scratch = std::env::temp_dir().join("gm-assistant");
            let asked = std::time::Instant::now();
            let answer = assistant::settle(
                asst::ask(&settings, key.as_deref(), &message, &scratch).await?,
                &lines,
            );
            let took = asked.elapsed().as_secs_f64();
            println!("answer took {took:.1} s");
            let mut scored = Vec::new();
            for e in answer.entries {
                let verdict = match e.action {
                    assistant::Action::Package | assistant::Action::Library => {
                        match asst::check("nix", &e.value).await? {
                            Some(c) if c.free && !c.broken => format!("checked ok ({})", c.name),
                            Some(c) => format!("REFUSED (free {}, broken {})", c.free, c.broken),
                            None => "REFUSED (no such package)".into(),
                        }
                    }
                    assistant::Action::Recipe => match index.recipes.get(&e.value) {
                        Some(r) if assistant::recipe_mentioned(&e.line, &e.value, r) => {
                            "recipe ok".into()
                        }
                        Some(_) => "recipe UNTICKED (line doesn't mention it)".into(),
                        None => "REFUSED (no such recipe)".into(),
                    },
                    _ => String::new(),
                };
                println!(
                    "{:?} {:?} <- {} | {} | {verdict}",
                    e.action, e.value, e.line, e.why
                );
                scored.push(serde_json::json!({
                    "line": e.line, "action": e.action, "value": e.value, "verdict": verdict,
                }));
            }
            // GM_ASSISTANT_JSON=FILE: the run for scoring (time, and each
            // entry with what Gimbal's checks said).
            if let Some(out) = std::env::var_os("GM_ASSISTANT_JSON") {
                let run = serde_json::json!({ "took": took, "entries": scored });
                std::fs::write(out, run.to_string()).map_err(|e| e.to_string())?;
            }
        }
        _ => return Err("see the usage at the top of examples/gm-assistant.rs".into()),
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match glib::MainContext::default().block_on(main_async(args)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
