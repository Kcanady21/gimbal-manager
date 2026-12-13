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
//! ```

use std::process::ExitCode;
use std::time::Duration;

use gimbal_ai::Dirs;
use gimbal_ai::client::Client;
use gimbal_ai::memory::mem_words;
use gimbal_ai::protocol::{ModelInfo, Status};
use gimbal_ai::quant::context_words;

fn usage() -> ExitCode {
    eprintln!(
        "gimbal-ai serve | status [--json] | models [--json] | load NAME [--anyway] [--json] | unload [NAME] | rescan"
    );
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let json = args.iter().any(|a| a == "--json");
    let anyway = args.iter().any(|a| a == "--anyway");
    let words: Vec<&str> = args
        .iter()
        .filter(|a| !a.starts_with("--"))
        .map(String::as_str)
        .collect();
    match words.as_slice() {
        ["serve"] => serve(&args),
        ["status"] => talk(None, |c| {
            let s: Status = c.call("status", serde_json::json!({}))?;
            if json {
                println!("{}", serde_json::to_string_pretty(&s).unwrap_or_default());
            } else {
                print_status(&s);
            }
            Ok(())
        }),
        ["models"] => talk(Some(Duration::from_secs(30)), |c| {
            let ms: Vec<ModelInfo> = c.call("models", serde_json::json!({}))?;
            if json {
                println!("{}", serde_json::to_string_pretty(&ms).unwrap_or_default());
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
                    println!("{line}");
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
                println!("{v}");
            } else {
                println!(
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
            println!("Unloaded.");
            Ok(())
        }),
        ["rescan"] => talk(Some(Duration::from_secs(120)), |c| {
            let v = c.call_value("rescan", serde_json::json!({}))?;
            println!(
                "{} models.",
                v.get("models").and_then(|n| n.as_u64()).unwrap_or(0)
            );
            Ok(())
        }),
        _ => usage(),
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
    println!("Local AI {} at {}", s.version, s.address);
    if s.loaded.is_empty() {
        println!("No model loaded.");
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
        println!("{line}");
    }
    if let Some(m) = &s.loading {
        println!("Loading {m}…");
    }
    for w in &s.queue {
        println!("{} waiting for {}", w.count, w.model);
    }
    if let Some(sw) = &s.last_swap {
        println!("Last swap: {} s", sw.seconds.round());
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
    println!("RAM free: {}", mem_words(s.memory.ram_free_mib));
    for c in cards {
        println!("Card {c}");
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
