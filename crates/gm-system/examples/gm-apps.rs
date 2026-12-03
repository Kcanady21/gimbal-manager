// SPDX-License-Identifier: GPL-3.0-or-later
//! `gm-apps`: drives gimbald from a terminal, for the build VM. Not shipped.
//!
//! gm-apps list
//! gm-apps install FILE [URL]
//! gm-apps remove ID
//! gm-apps apply

use std::path::Path;
use std::process::ExitCode;

use gm_system::{Client, Event};

fn show(event: Event) {
    match event {
        Event::Progress(f, stage) => println!("[{:3.0}%] {stage}", f * 100.0),
        Event::Log(line) => println!("    {line}"),
    }
}

async fn run(args: Vec<String>) -> Result<bool, String> {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    if let ["list"] = a.as_slice() {
        for d in gm_system::installed(Path::new("/etc/nixos"))?.debs {
            println!("{} {} ({:?}) {}", d.id, d.version, d.mode, d.summary);
        }
        return Ok(true);
    }
    let client = Client::system().await?;
    let outcome = match a.as_slice() {
        ["install", file] => client.install_deb(Path::new(file), "", show).await?,
        ["install", file, url] => client.install_deb(Path::new(file), url, show).await?,
        ["remove", id] => client.remove(id, show).await?,
        ["apply"] => client.apply(show).await?,
        _ => return Err("see the usage at the top of examples/gm-apps.rs".into()),
    };
    println!(
        "{}: {}",
        if outcome.ok { "ok" } else { "failed" },
        outcome.message
    );
    Ok(outcome.ok)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match glib::MainContext::default().block_on(run(args)) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            println!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
