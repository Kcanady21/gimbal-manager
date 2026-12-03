// SPDX-License-Identifier: GPL-3.0-or-later
//! `gm-assistant`: the assistant's lookup and request from a terminal, for
//! the build VM. Not shipped.
//!
//! gm-assistant search WORD        packages in the system's nixpkgs
//! gm-assistant check ATTR         exists, free, not broken?
//! gm-assistant ask SETTINGS LINE...
//!     asks the provider in the settings file (assistant.json form) about
//!     the lines; the key comes from the keyring, as in the app.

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
