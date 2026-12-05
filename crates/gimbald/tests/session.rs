// SPDX-License-Identifier: GPL-3.0-or-later
//! gimbald end to end, on a private dbus-daemon (started and stopped here by
//! PID), with tests/fixtures' fake nix-store and nixos-rebuild, and real
//! `.deb` files built with dpkg-deb. Nothing touches the system bus, Nix or
//! /etc.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use gm_core::apps::{Apps, Mode};
use gm_system::{Client, Event};

fn scratch(name: &str) -> PathBuf {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "gimbal-gimbald-test-{name}-{}-{unique}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

/// A private bus and a gimbald on it; both stopped when dropped.
struct Setup {
    dir: PathBuf,
    bus: Child,
    daemon: Child,
    address: String,
}

impl Drop for Setup {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
        let _ = self.bus.kill();
        let _ = self.bus.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Setup {
    fn new(name: &str) -> Setup {
        let dir = scratch(name);
        for sub in ["config", "state", "gcroots"] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        let mut bus = Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--nopidfile", "--print-address=1"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("dbus-daemon");
        let mut address = String::new();
        {
            use std::io::BufRead;
            let out = bus.stdout.as_mut().unwrap();
            std::io::BufReader::new(out)
                .read_line(&mut address)
                .unwrap();
        }
        let address = address.trim().to_string();
        let daemon = Command::new(env!("CARGO_BIN_EXE_gimbald"))
            .arg("--test-session")
            .env("DBUS_SESSION_BUS_ADDRESS", &address)
            .env("GIMBALD_CONFIG_DIR", dir.join("config"))
            .env("GIMBALD_STATE_DIR", dir.join("state"))
            .env("GIMBALD_GCROOTS", dir.join("gcroots"))
            .env("GIMBALD_REBUILD", fixture("fake-nixos-rebuild"))
            .env("GIMBALD_NIX_STORE", fixture("fake-nix-store"))
            .env("GIMBALD_NIX", fixture("fake-nix"))
            .env("GIMBALD_NIX_INDEX", fixture("nixpkgs-apps.json"))
            .env("GIMBALD_NIX_PACKAGES", fixture("nixpkgs-packages.json"))
            .spawn()
            .expect("gimbald");
        Setup {
            dir,
            bus,
            daemon,
            address,
        }
    }

    /// Runs `f` with a client on the private bus, in this test's own main
    /// context (tests run on several threads).
    fn with<T>(&self, f: impl AsyncFnOnce(Client) -> T) -> T {
        let ctx = glib::MainContext::new();
        ctx.with_thread_default(|| {
            ctx.block_on(async {
                let bus = gio::DBusConnection::for_address_future(
                    &self.address,
                    gio::DBusConnectionFlags::AUTHENTICATION_CLIENT
                        | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION,
                    None,
                )
                .await
                .expect("connect to the private bus");
                let client = Client::on(bus);
                let start = Instant::now();
                while client.busy().await.is_err() {
                    assert!(
                        start.elapsed() < Duration::from_secs(10),
                        "gimbald never came up"
                    );
                    glib::timeout_future(Duration::from_millis(50)).await;
                }
                f(client).await
            })
        })
        .unwrap()
    }

    fn apps(&self) -> Apps {
        gm_system::installed(&self.dir.join("config")).unwrap()
    }

    fn root(&self, id: &str) -> Option<PathBuf> {
        std::fs::read_link(self.dir.join("gcroots").join(id)).ok()
    }

    /// An AppImage: a fake ELF runtime (gm-core's fixture builder) and a real
    /// SquashFS image made with mksquashfs, holding a desktop file named
    /// `<id>.desktop` and metainfo with `version`.
    fn appimage(&self, id: &str, name: &str, version: &str, kind: u8) -> PathBuf {
        let app = self.dir.join(format!("appdir-{id}-{version}"));
        std::fs::create_dir_all(app.join("usr/share/applications")).unwrap();
        std::fs::create_dir_all(app.join("usr/share/metainfo")).unwrap();
        std::fs::write(
            app.join(format!("usr/share/applications/{id}.desktop")),
            format!("[Desktop Entry]\nName={name}\nComment=A test app\nExec=app\n"),
        )
        .unwrap();
        std::fs::write(
            app.join(format!("usr/share/metainfo/{id}.metainfo.xml")),
            format!("<component><developer_name>Test Vendor</developer_name><releases><release version=\"{version}\"/></releases></component>"),
        )
        .unwrap();
        std::os::unix::fs::symlink(
            format!("usr/share/applications/{id}.desktop"),
            app.join(format!("{id}.desktop")),
        )
        .unwrap();
        let image = self.dir.join(format!("{id}-{version}.sqfs"));
        let ok = Command::new("mksquashfs")
            .arg(&app)
            .arg(&image)
            .args(["-quiet", "-all-root", "-noappend"])
            .stdout(Stdio::null())
            .status()
            .expect("mksquashfs (squashfs-tools)")
            .success();
        assert!(ok);
        let (mut bytes, _) = gm_core::appimage::testing::fake_runtime(
            kind,
            &[(
                ".upd_info",
                b"gh-releases-zsync|vendor|app|latest|App-*.AppImage.zsync\0",
            )],
            &[],
        );
        bytes.extend(std::fs::read(&image).unwrap());
        let out = self.dir.join(format!("{name}-{version}-x86_64.AppImage"));
        std::fs::write(&out, bytes).unwrap();
        out
    }

    /// A real `.deb`, built with dpkg-deb.
    fn deb(&self, package: &str, version: &str, arch: &str) -> PathBuf {
        let root = self.dir.join(format!("build-{package}-{version}"));
        std::fs::create_dir_all(root.join("DEBIAN")).unwrap();
        std::fs::create_dir_all(root.join("usr/bin")).unwrap();
        std::fs::write(
            root.join("DEBIAN/control"),
            format!(
                "Package: {package}\nVersion: {version}\nArchitecture: {arch}\nMaintainer: Test Vendor <t@example.com>\nDepends: libgtk-3-0 (>= 3.0), libnss3 | libnss3-tools\nDescription: {package} for tests\n A test package.\n"
            ),
        )
        .unwrap();
        std::fs::write(root.join("usr/bin").join(package), "#!/bin/sh\necho hi\n").unwrap();
        let out = self.dir.join(format!("{package}_{version}_{arch}.deb"));
        let status = Command::new("dpkg-deb")
            .args(["--build", "--root-owner-group"])
            .arg(&root)
            .arg(&out)
            .stdout(Stdio::null())
            .status()
            .unwrap();
        assert!(status.success());
        out
    }
}

#[test]
fn a_deb_installs_and_is_recorded_with_its_store_copy() {
    let s = Setup::new("install");
    let deb = s.deb("hello-app", "1.2-3", "amd64");
    let mut events = Vec::new();
    let outcome = s.with(async |c| {
        c.install_deb(&deb, "https://example.com/hello.deb", |e| events.push(e))
            .await
            .unwrap()
    });
    assert!(outcome.ok, "{}", outcome.message);
    assert_eq!(
        outcome.message,
        "Installed hello-app for tests (hello-app), version 1.2-3."
    );
    let apps = s.apps();
    let app = apps.deb("hello-app").unwrap();
    assert_eq!(app.version, "1.2-3");
    assert_eq!(app.mode, Mode::Patch);
    assert_eq!(app.file, "hello-app_1.2-3_amd64.deb");
    assert_eq!(app.url.as_deref(), Some("https://example.com/hello.deb"));
    assert_eq!(app.depends, ["libgtk-3-0", "libnss3"]);
    assert_eq!(app.sha256.len(), 64);
    let root = s.root("hello-app").expect("a GC root");
    assert!(
        root.to_string_lossy()
            .ends_with("-hello-app_1.2-3_amd64.deb")
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::Log(l) if l.starts_with("building '")))
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::Progress(f, _) if *f > 0.2))
    );
    // The incoming copy is gone; the job log is kept.
    assert_eq!(
        std::fs::read_dir(s.dir.join("state/incoming"))
            .unwrap()
            .count(),
        0
    );
    assert!(s.dir.join("state/logs/job-1.log").exists());
    // Not busy afterwards.
    assert!(!s.with(async |c| c.busy().await.unwrap()));
}

#[test]
fn a_failed_patch_build_retries_in_compatibility_mode() {
    let s = Setup::new("fhs");
    let deb = s.deb("needs-fhs", "1", "amd64");
    let outcome = s.with(async |c| c.install_deb(&deb, "", |_| {}).await.unwrap());
    assert!(outcome.ok, "{}", outcome.message);
    assert!(outcome.message.ends_with("in compatibility mode."));
    assert_eq!(s.apps().deb("needs-fhs").unwrap().mode, Mode::Fhs);
    let rebuilds = std::fs::read_to_string(s.dir.join("state/rebuilds")).unwrap();
    assert_eq!(rebuilds.matches("--- rebuild").count(), 2);
}

#[test]
fn a_failed_install_puts_everything_back() {
    let s = Setup::new("broken");
    let good = s.deb("hello-app", "1", "amd64");
    let broken = s.deb("broken", "1", "amd64");
    s.with(async |c| assert!(c.install_deb(&good, "", |_| {}).await.unwrap().ok));
    let before = std::fs::read_to_string(s.dir.join("config/apps.json")).unwrap();
    let outcome = s.with(async |c| c.install_deb(&broken, "", |_| {}).await.unwrap());
    assert!(!outcome.ok);
    assert!(
        outcome
            .message
            .starts_with("Couldn't install broken for tests")
    );
    assert_eq!(
        std::fs::read_to_string(s.dir.join("config/apps.json")).unwrap(),
        before,
        "apps.json is back as it was"
    );
    assert!(s.root("broken").is_none(), "no GC root left behind");
    assert!(s.root("hello-app").is_some());
}

#[test]
fn removing_an_app_drops_it_and_its_root() {
    let s = Setup::new("remove");
    let deb = s.deb("hello-app", "1", "amd64");
    s.with(async |c| assert!(c.install_deb(&deb, "", |_| {}).await.unwrap().ok));
    let outcome = s.with(async |c| c.remove("hello-app", |_| {}).await.unwrap());
    assert!(outcome.ok, "{}", outcome.message);
    assert!(s.apps().debs.is_empty());
    assert!(s.root("hello-app").is_none());
    let again = s.with(async |c| c.remove("hello-app", |_| {}).await.unwrap());
    assert_eq!(again.message, "“hello-app” isn't installed.");
}

#[test]
fn files_that_arent_usable_debs_are_refused() {
    let s = Setup::new("refuse");
    let junk = s.dir.join("junk.deb");
    std::fs::write(&junk, b"not a package").unwrap();
    let outcome = s.with(async |c| c.install_deb(&junk, "", |_| {}).await.unwrap());
    assert!(!outcome.ok);
    assert_eq!(
        outcome.message,
        "That file isn't a .deb package Gimbal can read."
    );
    let arm = s.deb("arm-app", "1", "arm64");
    let outcome = s.with(async |c| c.install_deb(&arm, "", |_| {}).await.unwrap());
    assert!(outcome.message.contains("arm64"));
    assert!(!s.dir.join("config/apps.json").exists(), "nothing written");
    assert!(!s.dir.join("state/rebuilds").exists(), "no rebuild ran");
}

#[test]
fn one_job_at_a_time() {
    let s = Setup::new("busy");
    std::fs::write(s.dir.join("state/slow"), "").unwrap();
    let (first, second) = s.with(async |c| {
        let c = std::rc::Rc::new(c);
        let ctx = glib::MainContext::ref_thread_default();
        let slow = {
            let c = c.clone();
            ctx.spawn_local(async move { c.apply(|_| {}).await })
        };
        let quick = {
            let c = c.clone();
            ctx.spawn_local(async move {
                glib::timeout_future(Duration::from_millis(500)).await;
                c.apply(|_| {}).await
            })
        };
        (slow.await.unwrap(), quick.await.unwrap())
    });
    assert!(first.unwrap().ok);
    let err = second.unwrap_err();
    assert!(
        err.starts_with("Gimbal is already making a change"),
        "{err}"
    );
}

/// P5b, F14: search can install any top-level package in the system's
/// package list, recording unfree ones by pname; never one needing setup,
/// a nested one, or one the list doesn't have.
#[test]
fn any_listed_package_installs_from_search() {
    let s = Setup::new("search");
    let outcome = s.with(async |c| c.install_nixpkgs("localsend", "", |_| {}).await.unwrap());
    assert!(outcome.ok, "{}", outcome.message);
    assert_eq!(
        outcome.message,
        "Installed localsend, version 1.18.0, from NixOS."
    );
    let app = s.apps().nix("localsend").cloned().unwrap();
    assert!(!app.unfree);
    assert_eq!(app.pname, "localsend");

    let outcome = s.with(async |c| c.install_nixpkgs("unrar", "", |_| {}).await.unwrap());
    assert!(outcome.ok, "{}", outcome.message);
    let app = s.apps().nix("unrar").cloned().unwrap();
    assert!(app.unfree);
    assert_eq!(app.pname, "unrar");

    // A hand-listed nested attribute (the Flathub list) still installs.
    let outcome = s.with(async |c| {
        c.install_nixpkgs("kdePackages.okular", "org.kde.okular", |_| {})
            .await
            .unwrap()
    });
    assert!(outcome.ok, "{}", outcome.message);
    assert_eq!(s.apps().nix("kdePackages.okular").unwrap().name, "Okular");

    for (attr, why) in [
        ("steam", "needs more setup than installing a package"),
        (
            "kdePackages.dolphin",
            "isn't one of the NixOS apps Gimbal offers",
        ),
        (
            "no-such-package",
            "isn't one of the NixOS apps Gimbal offers",
        ),
    ] {
        let refused = s.with(async |c| c.install_nixpkgs(attr, "", |_| {}).await.unwrap());
        assert!(!refused.ok, "{attr}");
        assert!(refused.message.contains(why), "{attr}: {}", refused.message);
    }
    assert_eq!(s.apps().nixpkgs.len(), 3);
}

#[test]
fn the_nixos_version_installs_only_from_the_index_and_removes() {
    let s = Setup::new("nixpkgs");
    let outcome = s.with(async |c| c.install_nixpkgs("vscode", "code", |_| {}).await.unwrap());
    assert!(outcome.ok, "{}", outcome.message);
    assert_eq!(
        outcome.message,
        "Installed Visual Studio Code, version 1.95.3, from NixOS."
    );
    let apps = s.apps();
    let app = apps.nix("vscode").unwrap();
    assert_eq!(app.instead_of, "code");
    assert_eq!(app.version, "1.95.3");

    let refused = s.with(async |c| {
        c.install_nixpkgs("hello; rm -rf /", "", |_| {})
            .await
            .unwrap()
    });
    assert!(!refused.ok);
    assert!(
        refused
            .message
            .contains("isn't one of the NixOS apps Gimbal offers")
    );

    let removed = s.with(async |c| c.remove("vscode", |_| {}).await.unwrap());
    assert!(removed.ok, "{}", removed.message);
    assert_eq!(removed.message, "Removed Visual Studio Code.");
    assert!(s.apps().nixpkgs.is_empty());
}

fn t(
    id: &str,
    debs: &[&str],
    packages: &[&str],
    libraries: &[&str],
) -> gm_core::apps::TranslatedApp {
    let v = |x: &[&str]| x.iter().map(|d| d.to_string()).collect::<Vec<_>>();
    gm_core::apps::TranslatedApp {
        id: id.into(),
        name: id.trim_start_matches("command-").into(),
        instead_of: if id == "command-demo" {
            "demo.example/install.sh".into()
        } else {
            String::new()
        },
        debs: v(debs),
        packages: v(packages),
        libraries: v(libraries),
    }
}

#[test]
fn a_recipe_is_set_up_for_the_caller_and_taken_off_again() {
    let s = Setup::new("recipe");
    let me = std::process::Command::new("id")
        .arg("-un")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap();
    let outcome = s.with(async |c| {
        c.install_recipe("docker", "get.docker.com", |_| {})
            .await
            .unwrap()
    });
    assert!(outcome.ok, "{}", outcome.message);
    assert_eq!(outcome.message, "Set up Docker.");
    let apps = s.apps();
    let r = apps.recipe("docker").unwrap();
    assert_eq!(r.users, [me], "the caller, from the bus");
    assert_eq!(r.instead_of, "get.docker.com");

    let again = s.with(async |c| c.install_recipe("docker", "", |_| {}).await.unwrap());
    assert!(again.ok);
    assert_eq!(again.message, "Docker is already set up for you.");

    let refused = s.with(async |c| c.install_recipe("rootkit", "", |_| {}).await.unwrap());
    assert!(!refused.ok);
    assert!(refused.message.contains("isn't one of Gimbal's recipes"));

    let removed = s.with(async |c| c.remove("docker", |_| {}).await.unwrap());
    assert!(removed.ok, "{}", removed.message);
    assert_eq!(removed.message, "Removed Docker.");
    assert!(s.apps().recipes.is_empty());
}

#[test]
fn translated_packages_install_only_known_debian_names() {
    let s = Setup::new("translated");
    let outcome = s.with(async |c| {
        c.install_translated(
            &t("command-demo", &["git", "libfuse3-4", "libc6"], &[], &[]),
            |_| {},
        )
        .await
        .unwrap()
    });
    assert!(outcome.ok, "{}", outcome.message);
    let apps = s.apps();
    let got = apps.translated("command-demo").unwrap();
    assert_eq!(
        got.debs,
        ["git", "libfuse3-4"],
        "base names aren't recorded"
    );
    assert_eq!(got.instead_of, "demo.example/install.sh");

    let refused = s.with(async |c| {
        c.install_translated(&t("command-x", &["git", "evil"], &[], &[]), |_| {})
            .await
            .unwrap()
    });
    assert!(!refused.ok);
    assert!(refused.message.contains("evil"));
    let bad_id = s.with(async |c| {
        c.install_translated(&t("vscode", &["git"], &[], &[]), |_| {})
            .await
            .unwrap()
    });
    assert!(!bad_id.ok);

    let removed = s.with(async |c| c.remove("command-demo", |_| {}).await.unwrap());
    assert!(removed.ok, "{}", removed.message);
    assert!(s.apps().translated.is_empty());
}

#[test]
fn the_assistants_picks_are_checked_against_nixpkgs() {
    let s = Setup::new("attrs");
    let strs = |v: &[&str]| v.iter().map(|d| d.to_string()).collect::<Vec<_>>();
    let ok = s.with(async |c| {
        c.install_translated(&t("command-web", &[], &["nginx"], &["gtk4"]), |_| {})
            .await
            .unwrap()
    });
    assert!(ok.ok, "{}", ok.message);
    let got = s.apps().translated("command-web").unwrap().clone();
    assert_eq!(
        (got.packages, got.libraries),
        (strs(&["nginx"]), strs(&["gtk4"]))
    );
    for (attr, says) in [
        ("unfreeapp", "isn't free software"),
        ("brokenapp", "marked broken"),
        ("madeup", "has no package"),
        ("x; rm -rf /", "isn't a package name"),
    ] {
        let refused = s.with(async |c| {
            c.install_translated(&t("command-x", &[], &[attr], &[]), |_| {})
                .await
                .unwrap()
        });
        assert!(!refused.ok, "{attr}");
        assert!(
            refused.message.contains(says),
            "{attr}: {}",
            refused.message
        );
    }
    assert!(
        s.apps().translated("command-x").is_none(),
        "nothing written"
    );
}

#[test]
fn the_preview_reads_a_deb_without_root() {
    let s = Setup::new("preview");
    let deb = s.deb("hello-app", "2.0", "amd64");
    let p = gm_system::inspect_deb(&deb, "dpkg-deb").unwrap();
    assert_eq!(p.control.package, "hello-app");
    assert_eq!(p.control.version, "2.0");
    assert!(p.problem.is_none());
    assert!(p.scripts.is_empty());
    assert!(p.size > 0);
    let arm = s.deb("arm-app", "1", "arm64");
    assert!(
        gm_system::inspect_deb(&arm, "dpkg-deb")
            .unwrap()
            .problem
            .unwrap()
            .contains("arm64")
    );
    let junk = s.dir.join("junk.deb");
    std::fs::write(&junk, b"nope").unwrap();
    assert!(gm_system::inspect_deb(&junk, "dpkg-deb").is_err());
}

#[test]
fn an_appimage_installs_with_its_store_copy_and_update_information() {
    let s = Setup::new("appimage");
    let file = s.appimage("org.example.Tool", "Example Tool", "2.4.1", 2);
    let outcome = s.with(async |c| {
        c.install_appimage(&file, "https://example.com/Tool.AppImage", |_| {})
            .await
            .unwrap()
    });
    assert!(outcome.ok, "{}", outcome.message);
    assert_eq!(outcome.message, "Installed Example Tool, version 2.4.1.");
    let apps = s.apps();
    let app = apps.appimage("org.example.Tool").unwrap();
    assert_eq!(app.name, "Example Tool");
    assert_eq!(app.publisher, "Test Vendor");
    assert_eq!(app.file, "org.example.Tool-2.4.1.AppImage");
    assert_eq!(
        app.url.as_deref(),
        Some("https://example.com/Tool.AppImage")
    );
    assert_eq!(
        app.update_info.as_deref(),
        Some("gh-releases-zsync|vendor|app|latest|App-*.AppImage.zsync")
    );
    assert_eq!(app.sha256.len(), 64);
    let root = s.root("org.example.Tool").expect("a GC root");
    assert!(
        root.to_string_lossy()
            .ends_with("-org.example.Tool-2.4.1.AppImage")
    );
    // Nothing left in incoming: the copy, the extraction folder.
    assert_eq!(
        std::fs::read_dir(s.dir.join("state/incoming"))
            .unwrap()
            .count(),
        0
    );
    // Non-https links aren't kept.
    let again = s.appimage("org.example.Tool", "Example Tool", "2.5", 2);
    s.with(async |c| {
        assert!(
            c.install_appimage(&again, "http://x/y", |_| {})
                .await
                .unwrap()
                .ok
        )
    });
    let app = s.apps().appimage("org.example.Tool").cloned().unwrap();
    assert_eq!((app.version.as_str(), app.url), ("2.5", None));

    let outcome = s.with(async |c| c.remove("org.example.Tool", |_| {}).await.unwrap());
    assert!(outcome.ok, "{}", outcome.message);
    assert_eq!(outcome.message, "Removed Example Tool.");
    assert!(s.apps().appimages.is_empty());
    assert!(s.root("org.example.Tool").is_none());
}

#[test]
fn a_failed_appimage_build_puts_everything_back() {
    let s = Setup::new("appimage-broken");
    let good = s.appimage("org.example.Tool", "Example Tool", "1", 2);
    let broken = s.appimage("broken", "Broken", "1", 2);
    s.with(async |c| assert!(c.install_appimage(&good, "", |_| {}).await.unwrap().ok));
    let before = std::fs::read_to_string(s.dir.join("config/apps.json")).unwrap();
    let outcome = s.with(async |c| c.install_appimage(&broken, "", |_| {}).await.unwrap());
    assert!(!outcome.ok);
    assert_eq!(
        outcome.message,
        "Couldn't install Broken. Nothing was changed. The build log is under Details."
    );
    assert_eq!(
        std::fs::read_to_string(s.dir.join("config/apps.json")).unwrap(),
        before
    );
    assert!(s.root("broken").is_none());
}

#[test]
fn appimages_gimbal_cant_install_or_that_clash_are_refused() {
    let s = Setup::new("appimage-refuse");
    let type1 = s.appimage("org.example.Old", "Old", "1", 1);
    let outcome = s.with(async |c| c.install_appimage(&type1, "", |_| {}).await.unwrap());
    assert!(!outcome.ok);
    assert_eq!(outcome.message, gm_core::appimage::UNSUPPORTED);
    let junk = s.dir.join("junk.AppImage");
    std::fs::write(&junk, b"not an appimage at all, really").unwrap();
    let outcome = s.with(async |c| c.install_appimage(&junk, "", |_| {}).await.unwrap());
    assert_eq!(outcome.message, gm_core::appimage::NOT_FOR_THIS);
    assert!(!s.dir.join("config/apps.json").exists(), "nothing written");
    assert!(!s.dir.join("state/rebuilds").exists(), "no rebuild");

    // An AppImage may not take a .deb's id.
    let deb = s.deb("hello-app", "1", "amd64");
    s.with(async |c| assert!(c.install_deb(&deb, "", |_| {}).await.unwrap().ok));
    let clash = s.appimage("hello-app", "Hello", "2", 2);
    let outcome = s.with(async |c| c.install_appimage(&clash, "", |_| {}).await.unwrap());
    assert!(!outcome.ok);
    assert_eq!(
        outcome.message,
        "“Hello” is already installed from a .deb. Remove it first."
    );
    assert!(s.apps().appimages.is_empty());
    assert_eq!(
        std::fs::read_to_string(s.dir.join("state/rebuilds"))
            .unwrap()
            .matches("--- rebuild")
            .count(),
        1
    );
}
