// SPDX-License-Identifier: GPL-3.0-or-later
//! `gimbal-ai`: Gimbal's local AI director (gimbal-manager-prompts/
//! AI4-the-director.md, docs/director.md).
//!
//! ```text
//! gimbal-ai serve                 run the director (what gimbal-ai.service runs)
//! gimbal-ai status [--json]       what's loaded, the queue, memory
//! gimbal-ai models [--json]       every model by its stable name
//! gimbal-ai load NAME [--anyway]  load a model (--anyway skips the memory check)
//! gimbal-ai unload [NAME]         unload a model, or every model
//! gimbal-ai rescan                look for models again
//! gimbal-ai calibrate NAME [--thorough] [--at-all] [--stop]
//!                                 find the largest context that fits (AI4b),
//!                                 following its progress; --stop stops it
//! gimbal-ai calibration NAME      the stored result
//! ```

use std::process::ExitCode;

/// A line on standard output; a reader that went away (`| head`) ends the
/// command quietly instead of a panic.
macro_rules! out {
    ($($t:tt)*) => {{
        use std::io::Write;
        if writeln!(std::io::stdout(), $($t)*).is_err() {
            std::process::exit(0);
        }
    }};
}
use std::time::Duration;

use gimbal_ai::Dirs;
use gimbal_ai::client::Client;
use gimbal_ai::memory::mem_words;
use gimbal_ai::protocol::{ModelInfo, Status};
use gimbal_ai::quant::context_words;

fn usage() -> ExitCode {
    eprintln!(
        "gimbal-ai serve | status [--json] | models [--json] | load NAME [--anyway] [--json] | unload [NAME] | rescan | calibrate NAME [--thorough] [--at-all] [--stop] | calibration NAME [--json] | recommend [--json] | downloads [--json]"
    );
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let json = args.iter().any(|a| a == "--json");
    let anyway = args.iter().any(|a| a == "--anyway");
    // Words, with a flag's value (`--port N`) left out: `serve --port 13400`
    // is still `serve`.
    let mut words: Vec<&str> = Vec::new();
    let mut skip_next = false;
    for a in &args {
        if skip_next {
            skip_next = false;
            continue;
        }
        if a.starts_with("--") {
            skip_next = matches!(a.as_str(), "--port");
            continue;
        }
        words.push(a.as_str());
    }
    match words.as_slice() {
        ["serve"] => serve(&args),
        ["status"] => talk(None, |c| {
            let s: Status = c.call("status", serde_json::json!({}))?;
            if json {
                out!("{}", serde_json::to_string_pretty(&s).unwrap_or_default());
            } else {
                print_status(&s);
            }
            Ok(())
        }),
        ["models"] => talk(Some(Duration::from_secs(30)), |c| {
            let ms: Vec<ModelInfo> = c.call("models", serde_json::json!({}))?;
            if json {
                out!("{}", serde_json::to_string_pretty(&ms).unwrap_or_default());
            } else {
                for m in ms {
                    let mut line = format!(
                        "{}  {}  {} context",
                        m.name,
                        m.engine.as_deref().unwrap_or("no engine"),
                        context_words(m.context)
                    );
                    if m.loaded {
                        line.push_str("  loaded");
                    }
                    if m.default {
                        line.push_str("  default");
                    }
                    if m.offline {
                        line.push_str("  on a drive that isn't connected");
                    }
                    out!("{line}");
                }
            }
            Ok(())
        }),
        ["load", name] => talk(None, |c| {
            let v = c.call_value(
                "load",
                serde_json::json!({ "name": name, "anyway": anyway }),
            )?;
            if json {
                out!("{v}");
            } else {
                out!(
                    "{} is loaded.",
                    v.get("name").and_then(|n| n.as_str()).unwrap_or(name)
                );
            }
            Ok(())
        }),
        ["unload"] | ["unload", _] => talk(None, |c| {
            let params = match words.get(1) {
                Some(n) => serde_json::json!({ "name": n }),
                None => serde_json::json!({}),
            };
            c.call_value("unload", params)?;
            out!("Unloaded.");
            Ok(())
        }),
        ["rescan"] => talk(Some(Duration::from_secs(120)), |c| {
            let v = c.call_value("rescan", serde_json::json!({}))?;
            out!(
                "{} models.",
                v.get("models").and_then(|n| n.as_u64()).unwrap_or(0)
            );
            Ok(())
        }),
        ["calibrate", name] if args.iter().any(|a| a == "--stop") => {
            talk(Some(Duration::from_secs(600)), |c| {
                let v = c.call_value("calibrate.cancel", serde_json::json!({ "name": name }))?;
                out!(
                    "{}",
                    if v["stopped"] == true {
                        "Stopped; what was measured is kept."
                    } else {
                        "It wasn't calibrating."
                    }
                );
                Ok(())
            })
        }
        ["calibrate", name] => {
            let mode = if args.iter().any(|a| a == "--thorough") {
                "thorough"
            } else {
                "quick"
            };
            let at_all = args.iter().any(|a| a == "--at-all");
            talk(Some(Duration::from_secs(30)), |c| {
                let v = c.call_value(
                    "calibrate",
                    serde_json::json!({ "name": name, "mode": mode, "at_all": at_all }),
                )?;
                let name = v["name"].as_str().unwrap_or(name).to_string();
                out!("Calibrating {name} ({mode}). Ctrl+C leaves it running.");
                let socket = Dirs::from_env().socket();
                let events = Client::connect(&socket, None)?;
                let mut last = String::new();
                events.events(|e| {
                    if e["name"].as_str() != Some(name.as_str()) {
                        return true;
                    }
                    match e["event"].as_str() {
                        Some("calibrating") => {
                            let line = progress_line(&e);
                            if line != last {
                                out!("{line}");
                                last = line;
                            }
                            true
                        }
                        Some("calibrated") => {
                            if let Ok(r) = serde_json::from_value::<
                                gimbal_ai::calibration::Calibration,
                            >(e["result"].clone())
                            {
                                print_result(&r);
                            }
                            false
                        }
                        Some("calibration_failed") => {
                            out!("It couldn't finish: {}", e["reason"].as_str().unwrap_or(""));
                            false
                        }
                        _ => true,
                    }
                })
            })
        }
        ["calibration", name] => talk(Some(Duration::from_secs(30)), |c| {
            let info: gimbal_ai::protocol::CalibInfo =
                c.call("calibration", serde_json::json!({ "name": name }))?;
            if json {
                out!(
                    "{}",
                    serde_json::to_string_pretty(&info).unwrap_or_default()
                );
                return Ok(());
            }
            if let Some(w) = &info.not_offered {
                out!("{w}.");
                return Ok(());
            }
            match &info.result {
                Some(r) => {
                    print_result(r);
                    if let Some(o) = &info.old {
                        out!("{o}");
                    }
                }
                None => out!(
                    "Not calibrated yet. Quick takes {}; Thorough {} or more.",
                    gimbal_ai::calibration::minutes_words(info.quick_s),
                    gimbal_ai::calibration::minutes_words(info.thorough_s)
                ),
            }
            Ok(())
        }),
        // AI6: the recommended model for this computer.
        ["recommend"] => talk(Some(Duration::from_secs(30)), |c| {
            let v = c.call_value("recommend", serde_json::json!({}))?;
            if json {
                out!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
                return Ok(());
            }
            let r = &v["recommendation"];
            out!(
                "Tier {}: {} ({}).",
                r["tier"].as_str().unwrap_or("?"),
                r["pick"]["title"].as_str().unwrap_or("?"),
                r["pick"]["quant"].as_str().unwrap_or("")
            );
            out!("Why: {}.", r["why"].as_str().unwrap_or(""));
            if let Some(n) = r["installed"].as_str() {
                out!("Installed as {n}.");
            }
            Ok(())
        }),
        // AI7: the Hugging Face downloads.
        ["downloads"] => talk(Some(Duration::from_secs(30)), |c| {
            let v = c.call_value("models.downloads", serde_json::json!({}))?;
            if json {
                out!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
                return Ok(());
            }
            let list = v.as_array().cloned().unwrap_or_default();
            if list.is_empty() {
                out!("No downloads.");
            }
            for j in list {
                out!(
                    "{}  {}  {} of {}  {}",
                    j["job"],
                    j["title"].as_str().unwrap_or(""),
                    gimbal_ai::quant::size_words(j["bytes"].as_u64().unwrap_or(0)),
                    gimbal_ai::quant::size_words(j["total"].as_u64().unwrap_or(0)),
                    j["state"].as_str().unwrap_or("")
                );
            }
            Ok(())
        }),
        _ => usage(),
    }
}

/// "64K fits, trying 128K", "paused while you use it".
fn progress_line(e: &serde_json::Value) -> String {
    if e["paused"] == true {
        return format!(
            "Paused: {}.",
            e["why"].as_str().unwrap_or("waiting for a quiet minute")
        );
    }
    let size = e["size"].as_u64().unwrap_or(0);
    let mut line = format!(
        "{} step {} of {}: ",
        if e["phase"] == "thorough" {
            "Thorough"
        } else {
            "Quick"
        },
        e["step"].as_u64().unwrap_or(0),
        e["of"].as_u64().unwrap_or(0)
    );
    if e["phase"] == "thorough" {
        line.push_str(&format!("filling {} tokens", context_words(size)));
    } else {
        if let Some(f) = e["at_all"].as_u64() {
            line.push_str(&format!("{} fits, ", context_words(f)));
        }
        if size == 0 {
            line.push_str("letting the engine pick a first size");
        } else {
            line.push_str(&format!("trying {}", context_words(size)));
        }
    }
    if let Some(left) = e["left_s"].as_f64() {
        line.push_str(&format!(
            " ({} left)",
            gimbal_ai::calibration::minutes_words(left)
        ));
    }
    line
}

fn print_result(r: &gimbal_ai::calibration::Calibration) {
    use gimbal_ai::calibration::Fit;
    let fit = |f: &Fit| {
        let mut s = context_words(f.context);
        if f.estimated {
            s.push_str(" (estimated)");
        }
        if let Some(free) = f.screens_free_mib {
            s.push_str(&format!(", {} left on the screens' card", mem_words(free)));
        }
        s
    };
    if !r.finished {
        out!("Unfinished (stopped).");
    }
    match (&r.on_cards, &r.at_all) {
        (Some(c), Some(a)) if c.context != a.context => {
            out!("Fits on the graphics cards: {} (full speed).", fit(c));
            out!("Fits at all: {} (part of the model in RAM).", fit(a));
        }
        (Some(c), _) => out!("Fits on the graphics cards: {} (full speed).", fit(c)),
        (None, Some(a)) => out!("Largest size that fits: {}.", fit(a)),
        (None, None) => out!("No size fitted."),
    }
    for t in &r.tries {
        let cards: Vec<String> = t
            .cards
            .iter()
            .map(|c| {
                format!(
                    "{} +{} ({} free)",
                    c.pci,
                    mem_words(c.used_mib),
                    mem_words(c.free_mib)
                )
            })
            .collect();
        out!(
            "  {} {:?} in {:.1} s{}{}",
            context_words(t.context),
            t.outcome,
            t.seconds,
            if cards.is_empty() {
                String::new()
            } else {
                format!(": {}", cards.join(", "))
            },
            t.note
                .as_deref()
                .map(|n| format!(" — {n}"))
                .unwrap_or_default()
        );
    }
    if !r.rows.is_empty() {
        out!("Length  Prompt t/s  Writing t/s  Answered");
        for row in &r.rows {
            out!(
                "{:>6}  {:>10}  {:>11}  {}",
                context_words(row.length),
                row.prefill_tps.map_or("-".into(), |x| format!("{x:.0}")),
                row.generate_tps.map_or("-".into(), |x| format!("{x:.1}")),
                match (&row.error, row.answered, row.found) {
                    (Some(e), _, _) => format!("no: {e}"),
                    (None, true, true) => "yes".into(),
                    (None, true, false) => "yes, but missed the detail at the start".into(),
                    _ => "no".into(),
                }
            );
        }
    }
    let mut said: Vec<&String> = Vec::new();
    for n in r.notes.iter().chain(
        r.on_cards
            .iter()
            .chain(r.at_all.iter())
            .flat_map(|f| f.notes.iter()),
    ) {
        if !said.contains(&n) {
            out!("{n}");
            said.push(n);
        }
    }
}

fn talk(
    timeout: Option<Duration>,
    f: impl FnOnce(&mut Client) -> Result<(), gimbal_ai::client::Failed>,
) -> ExitCode {
    let socket = Dirs::from_env().socket();
    let r = Client::connect(&socket, timeout).and_then(|mut c| f(&mut c));
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) if e.code.as_deref() == Some("connect") => {
            eprintln!("Local AI isn't running.");
            ExitCode::from(3)
        }
        Err(e) => {
            eprintln!("{}", e.message);
            ExitCode::from(1)
        }
    }
}

fn print_status(s: &Status) {
    out!("Local AI {} at {}", s.version, s.address);
    if s.loaded.is_empty() {
        out!("No model loaded.");
    }
    for l in &s.loaded {
        let mut line = format!(
            "Loaded: {} · {} · {} context",
            l.name,
            l.engine,
            context_words(l.context)
        );
        if let Some(u) = l.uses_mib {
            line.push_str(&format!(" · uses about {}", mem_words(u)));
        }
        if l.answering > 0 {
            line.push_str(&format!(" · answering {}", l.answering));
        }
        if l.outside {
            line.push_str(" · loaded outside Gimbal");
        }
        out!("{line}");
    }
    if let Some(m) = &s.loading {
        out!("Loading {m}…");
    }
    for w in &s.queue {
        out!("{} waiting for {}", w.count, w.model);
    }
    if let Some(sw) = &s.last_swap {
        out!("Last swap: {} s", sw.seconds.round());
    }
    let cards: Vec<String> = s
        .memory
        .cards
        .iter()
        .map(|c| {
            format!(
                "{} {} free of {}{}",
                c.pci,
                mem_words(c.free_mib),
                mem_words(c.total_mib),
                if c.display { " (screens)" } else { "" }
            )
        })
        .collect();
    if let Some(c) = &s.calibration {
        out!(
            "Calibrating {}: {}",
            c.name,
            progress_line(&serde_json::to_value(c).unwrap_or_default())
        );
    }
    for w in &s.calibration_waiting {
        out!("Waiting to calibrate: {w}");
    }
    // AI9: a line for each Speech switch that's on.
    for (words, l) in [
        ("Speech to text", &s.speech.to_text),
        ("Reading aloud", &s.speech.aloud),
    ] {
        if !l.on {
            continue;
        }
        let mut line = format!("{words}: ");
        if l.ready {
            line.push_str(l.model.as_deref().unwrap_or("ready"));
            if let Some(v) = &l.voice {
                line.push_str(&format!(" · voice {v}"));
            }
            if l.running {
                line.push_str(match l.device.as_deref() {
                    Some("processor") => " · running on the processor",
                    Some(_) => " · running on a graphics card",
                    None => " · running",
                });
            }
        } else {
            line.push_str(l.why.as_deref().unwrap_or("not ready"));
        }
        out!("{line}");
    }
    out!("RAM free: {}", mem_words(s.memory.ram_free_mib));
    for c in cards {
        out!("Card {c}");
    }
}

fn serve(args: &[String]) -> ExitCode {
    let mut cfg = gimbal_ai::director::Config::default();
    // --port N: tests and live checks on another port.
    if let Some(i) = args.iter().position(|a| a == "--port")
        && let Some(p) = args.get(i + 1).and_then(|p| p.parse().ok())
    {
        cfg.port = p;
    }
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("gimbal-ai: {e}");
            return ExitCode::from(1);
        }
    };
    let dir = gimbal_ai::director::Director::new(cfg, gimbal_ai::director::World::real());
    match rt.block_on(gimbal_ai::director::serve(dir)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("gimbal-ai: {e}");
            ExitCode::from(1)
        }
    }
}
