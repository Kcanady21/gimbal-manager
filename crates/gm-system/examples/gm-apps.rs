// SPDX-License-Identifier: GPL-3.0-or-later
//! `gm-apps`: drives gimbald from a terminal, for the build VM. Not shipped.
//!
//! gm-apps list
//! gm-apps install FILE [URL]
//! gm-apps inspect-appimage FILE          (the preview's reading, no gimbald)
//! gm-apps install-appimage FILE [URL]
//! gm-apps check-updates                  (the installed AppImages, no cache)
//! gm-apps download-update ID DIR         (download and check only)
//! gm-apps install-nixpkgs ATTR [DEB-NAME]
//! gm-apps install-recipe ID [INSTEAD-OF]
//! gm-apps install-translated ID NAME DEB...
//! gm-apps install-attrs ID NAME ATTR...   (nixpkgs attributes, checked)
//! gm-apps install-libraries ID NAME ATTR... (their libraries for nix-ld)
//! gm-apps remove ID
//! gm-apps set-deb-mode ID fhs|patch      (compatibility or normal mode, P5f)
//! gm-apps apply
//!
//! With GM_APPS_SESSION=1 it talks to a gimbald on the session bus (a test
//! gimbald started with --test-session); GM_APPS_CONFIG_DIR sets where
//! `list` reads apps.json (default /etc/nixos).

use std::path::Path;
use std::process::ExitCode;

use gm_core::apps::TranslatedApp;
use gm_system::{Client, Event};

fn app(id: &str, name: &str, debs: Vec<String>, packages: Vec<String>) -> TranslatedApp {
    TranslatedApp {
        id: id.into(),
        name: name.into(),
        instead_of: String::new(),
        debs,
        packages,
        libraries: vec![],
    }
}

fn show(event: Event) {
    match event {
        Event::Progress(f, stage) => println!("[{:3.0}%] {stage}", f * 100.0),
        Event::Log(line) => println!("    {line}"),
    }
}

async fn run(args: Vec<String>) -> Result<bool, String> {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    if let ["list"] = a.as_slice() {
        let dir = std::env::var("GM_APPS_CONFIG_DIR").unwrap_or_else(|_| "/etc/nixos".into());
        let apps = gm_system::installed(Path::new(&dir))?;
        for d in apps.debs {
            println!("{} {} ({:?}) {}", d.id, d.version, d.mode, d.summary);
        }
        for a in apps.appimages {
            println!("{} {} (AppImage) {}", a.id, a.version, a.name);
        }
        return Ok(true);
    }
    if let ["check-updates"] | ["download-update", _, _] = a.as_slice() {
        use gm_system::appimage_update as u;
        let dir = std::env::var("GM_APPS_CONFIG_DIR").unwrap_or_else(|_| "/etc/nixos".into());
        let apps = gm_system::installed(Path::new(&dir))?.appimages;
        let checks = u::check_all(
            &apps,
            &Default::default(),
            true,
            Path::new("/nix/var/nix/gcroots/gimbal"),
        );
        if let ["download-update", id, out] = a.as_slice() {
            let available = checks
                .get(*id)
                .and_then(|c| c.available.clone())
                .ok_or("no update available for that id")?;
            let mut last = 0;
            let file = u::download(&available, Path::new(out), |f| {
                let pct = (f * 100.0) as u32;
                if pct >= last + 10 {
                    last = pct;
                    println!("[{pct:3}%] downloading");
                }
            })
            .await?;
            println!("downloaded and checked: {}", file.display());
            let p = gm_system::inspect_appimage(&file, "unsquashfs")?;
            println!("{} {} ({})", p.meta.name, p.meta.version, p.meta.id);
            return Ok(p.meta.id == *id);
        }
        for (id, c) in &checks {
            println!("{id} {}: {:?}", c.installed, c);
        }
        return Ok(true);
    }
    if let ["inspect-appimage", file] = a.as_slice() {
        let p = gm_system::inspect_appimage(Path::new(file), "unsquashfs")?;
        println!("{p:#?}");
        return Ok(p.problem.is_none());
    }
    let client = if std::env::var_os("GM_APPS_SESSION").is_some() {
        let bus = gio::bus_get_future(gio::BusType::Session)
            .await
            .map_err(|e| e.to_string())?;
        Client::on(bus)
    } else {
        Client::system().await?
    };
    let outcome = match a.as_slice() {
        ["install", file] => client.install_deb(Path::new(file), "", show).await?,
        ["install", file, url] => client.install_deb(Path::new(file), url, show).await?,
        ["install-appimage", file] => client.install_appimage(Path::new(file), "", show).await?,
        ["install-appimage", file, url] => {
            client.install_appimage(Path::new(file), url, show).await?
        }
        ["install-nixpkgs", attr] => {
            client
                .install_nixpkgs(attr, "", gm_core::apps::Channel::Stable, show)
                .await?
        }
        ["install-nixpkgs", attr, deb] => {
            client
                .install_nixpkgs(attr, deb, gm_core::apps::Channel::Stable, show)
                .await?
        }
        ["install-attrs", id, name, attrs @ ..] => {
            let attrs: Vec<String> = attrs.iter().map(|d| d.to_string()).collect();
            client
                .install_translated(&app(id, name, vec![], attrs), show)
                .await?
        }
        ["install-libraries", id, name, attrs @ ..] => {
            let mut a = app(id, name, vec![], vec![]);
            a.libraries = attrs.iter().map(|d| d.to_string()).collect();
            client.install_translated(&a, show).await?
        }
        ["install-translated", id, name, debs @ ..] => {
            let debs: Vec<String> = debs.iter().map(|d| d.to_string()).collect();
            client
                .install_translated(&app(id, name, debs, vec![]), show)
                .await?
        }
        ["install-recipe", id] => {
            client
                .install_recipe(id, "", gm_core::apps::Channel::Stable, show)
                .await?
        }
        ["install-recipe", id, of] => {
            client
                .install_recipe(id, of, gm_core::apps::Channel::Stable, show)
                .await?
        }
        ["remove", id] => client.remove(id, show).await?,
        ["set-deb-mode", id, mode] => client.set_deb_mode(id, mode, show).await?,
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
