// SPDX-License-Identifier: GPL-3.0-or-later
//! Export & restore (M24) on fixture home folders in a temporary folder:
//! an export with and without a password, staged back and compared; the
//! restart's swap; Put back; another Linux's home with clashing settings.
//! Uses the real `tar` and `zstd`.

use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use gm_core::export::{self as ex, Flatpaks, Manifest};
use gm_core::restore::{self as rs, Kind};
use gm_system::export::{self as exs, Progress};
use gm_system::restore::{self as rss, Source, StagePlan};

struct Tmp(PathBuf);

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::process::Command::new("chmod")
            .args(["-R", "u+rwX"])
            .arg(&self.0)
            .status();
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn tmp(name: &str) -> Tmp {
    let p = std::env::temp_dir().join(format!("gm-m24-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    Tmp(p)
}

fn write(p: &Path, text: &str) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

/// A home folder like the laptop's, trimmed.
fn gimbal_home(home: &Path) {
    write(&home.join("Documents/notes.txt"), "notes");
    write(&home.join("Documents/deep/a/b.txt"), "deep");
    std::fs::create_dir_all(home.join("Music")).unwrap();
    write(
        &home.join(".config/zen/profiles.ini"),
        "[Profile0]\nPath=abc.default\n",
    );
    write(
        &home.join(".config/mango/monitors.conf"),
        "monitorrule=eDP-1\n",
    );
    symlink(
        "/nix/store/x4b0-home-manager-files/.config/mango/config.conf",
        home.join(".config/mango/config.conf"),
    )
    .unwrap();
    symlink("Documents/notes.txt", home.join("link-to-notes")).unwrap();
    write(&home.join(".ssh/id_ed25519"), "secret key");
    std::fs::set_permissions(
        home.join(".ssh/id_ed25519"),
        std::fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    write(&home.join(".cache/thumbnails/x.png"), "cache");
    write(&home.join(".local/share/Trash/files/old.txt"), "trash");
    write(&home.join(".local/share/keyrings/login.keyring"), "keyring");
    write(
        &home.join(".var/app/com.moonlight_stream.Moonlight/config/m.conf"),
        "m",
    );
    let _ = std::os::unix::net::UnixListener::bind(home.join(".local/share/socket"));
}

fn config(dir: &Path) {
    write(
        &dir.join("keyboard.json"),
        "{\"version\":1,\"layout\":\"us\",\"variant\":\"workman\"}\n",
    );
    write(&dir.join("configuration.nix"), "{ }\n");
    write(&dir.join("users.json"), "{\"version\":1,\"people\":[]}\n");
}

fn export(home: &Path, cfg: &Path, dest: &Path, password: Option<&str>) -> PathBuf {
    let walk = exs::walk(home, None, &Progress::default()).unwrap();
    let chosen: Vec<String> = walk.tops.iter().map(|t| t.name.clone()).collect();
    exs::run_export(
        exs::ExportPlan {
            home: home.to_path_buf(),
            config_dir: cfg.to_path_buf(),
            dest: dest.join(ex::folder_name("Kyle", "2026-12-07")),
            split: false,
            chosen,
            left_out: Vec::new(),
            password: password.map(str::to_string),
            manifest: Manifest {
                format: ex::FORMAT,
                made: "2026-12-07 20:00".into(),
                username: "kyle".into(),
                computer: "kyle-framework".into(),
                ..Manifest::default()
            },
            flatpaks: Flatpaks::default(),
            list_file: dest.join("list"),
            nix_store: "nix-store-not-here".into(),
        },
        Progress::new(),
    )
    .unwrap()
}

fn stage_export(dir: &Path, home: &Path, password: Option<&str>) -> gm_core::restore::Pending {
    let (manifest, sums) = exs::read_export(dir).unwrap();
    let all = manifest.included.clone();
    rss::stage(
        StagePlan {
            home: home.to_path_buf(),
            kind: Kind::Export,
            source: Source::Export {
                dir: dir.to_path_buf(),
                manifest: Box::new(manifest.clone()),
                sums,
                password: password.map(str::to_string),
            },
            chosen: all.clone(),
            all,
            words: manifest.words(),
            old_username: String::new(),
            list_file: home.join("../list2"),
        },
        Progress::new(),
    )
    .unwrap()
}

#[test]
fn export_and_stage_back() {
    let t = tmp("roundtrip");
    let (home, cfg, drive) = (t.0.join("home"), t.0.join("etc"), t.0.join("usb"));
    gimbal_home(&home);
    config(&cfg);
    std::fs::create_dir_all(&drive).unwrap();

    let walk = exs::walk(&home, None, &Progress::default()).unwrap();
    assert!(walk.paths.iter().any(|p| p == "Documents/deep/a/b.txt"));
    assert!(walk.paths.iter().any(|p| p == "link-to-notes"));
    assert!(!walk.paths.iter().any(|p| p.starts_with(".cache")));
    assert!(!walk.paths.iter().any(|p| p.contains("Trash")));
    assert!(!walk.paths.iter().any(|p| p == ".config/mango/config.conf"));
    assert!(!walk.paths.iter().any(|p| p.ends_with("socket")));

    let dir = export(&home, &cfg, &drive, None);
    let (m, sums) = exs::read_export(&dir).unwrap();
    assert_eq!(m.choices, vec!["keyboard.json"], "never users.json");
    assert!(dir.join("choices/keyboard.json").is_file());
    assert!(!dir.join("choices/configuration.nix").exists());
    assert!(m.home_bytes > 0);
    assert!(sums.iter().any(|(_, p)| p == "home.tar.zst"));

    // Staged into a fresh home.
    let new = t.0.join("new/kyle");
    std::fs::create_dir_all(&new).unwrap();
    let p = stage_export(&dir, &new, None);
    let staged = new.join(rs::DIR).join(rs::STAGED);
    assert_eq!(
        std::fs::read_to_string(staged.join("Documents/deep/a/b.txt")).unwrap(),
        "deep"
    );
    assert_eq!(
        std::fs::read_link(staged.join("link-to-notes")).unwrap(),
        PathBuf::from("Documents/notes.txt")
    );
    assert_eq!(
        std::fs::metadata(staged.join(".ssh/id_ed25519"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    assert!(staged.join("Music").is_dir(), "empty folders travel");
    assert!(!staged.join(".cache").exists());
    assert!(!staged.join(".config/mango/config.conf").exists());
    assert!(p.entries.contains(&".config/zen".to_string()));
    assert!(p.entries.contains(&"Documents".to_string()));
    assert!(!p.entries.contains(&".config".to_string()));
    assert!(p.set_aside.is_empty(), "nothing set aside from Gimbal OS");

    // A damaged piece stops the staging.
    let mut bytes = std::fs::read(dir.join("home.tar.zst")).unwrap();
    let mid = bytes.len() / 2;
    bytes[mid] ^= 0xff;
    std::fs::write(dir.join("home.tar.zst"), bytes).unwrap();
    let (manifest, sums) = exs::read_export(&dir).unwrap();
    let all = manifest.included.clone();
    let err = rss::stage(
        StagePlan {
            home: new.clone(),
            kind: Kind::Export,
            source: Source::Export {
                dir: dir.clone(),
                manifest: Box::new(manifest.clone()),
                sums,
                password: None,
            },
            chosen: all.clone(),
            all,
            words: String::new(),
            old_username: String::new(),
            list_file: t.0.join("list3"),
        },
        Progress::new(),
    )
    .unwrap_err();
    assert!(
        err.contains("damaged") || err.contains("couldn't be read"),
        "{err}"
    );
}

#[test]
fn password_protected_export() {
    // age 1.3 with its batchpass plugin (Gimbal OS has it; this machine may
    // not): checked in the build VM then.
    let has_age = std::process::Command::new("age-plugin-batchpass")
        .arg("--help")
        .output()
        .is_ok();
    if !has_age {
        eprintln!("age-plugin-batchpass isn't installed here; skipped");
        return;
    }
    let t = tmp("password");
    let (home, cfg, drive) = (t.0.join("home"), t.0.join("etc"), t.0.join("usb"));
    gimbal_home(&home);
    config(&cfg);
    std::fs::create_dir_all(&drive).unwrap();
    let dir = export(&home, &cfg, &drive, Some("correct horse"));
    let (m, _) = exs::read_export(&dir).unwrap();
    assert!(m.password);
    assert!(dir.join("home.tar.zst.age").is_file());
    assert!(!dir.join("home.tar.zst").exists());
    assert!(
        rss::check_password(&dir, &m, "wrong")
            .unwrap_err()
            .contains("doesn't open")
    );
    rss::check_password(&dir, &m, "correct horse").unwrap();
    let new = t.0.join("new/kyle");
    std::fs::create_dir_all(&new).unwrap();
    stage_export(&dir, &new, Some("correct horse"));
    assert_eq!(
        std::fs::read_to_string(new.join(rs::DIR).join("staged/.ssh/id_ed25519")).unwrap(),
        "secret key"
    );
}

#[test]
fn restart_swap_and_put_back() {
    let t = tmp("swap");
    let (home, cfg, drive) = (t.0.join("home"), t.0.join("etc"), t.0.join("usb"));
    gimbal_home(&home);
    config(&cfg);
    std::fs::create_dir_all(&drive).unwrap();
    let dir = export(&home, &cfg, &drive, None);

    // The new system has its own Zen profile and Home Manager's link.
    let new = t.0.join("new/kyle");
    write(&new.join(".config/zen/profiles.ini"), "fresh");
    std::fs::create_dir_all(new.join(".config/mango")).unwrap();
    symlink(
        "/nix/store/new-hm/config.conf",
        new.join(".config/mango/config.conf"),
    )
    .unwrap();
    write(&new.join(".config/noctalia/x"), "kept");
    // A folder that can't be moved aside (in real homes: a drive's mount
    // point, owned by root): the rest still goes in.
    std::fs::create_dir_all(new.join("Music")).unwrap();
    std::fs::set_permissions(new.join("Music"), std::fs::Permissions::from_mode(0o555)).unwrap();
    let p = stage_export(&dir, &new, None);
    rss::write_pending(&new, &p).unwrap();
    assert!(rss::pending(&new).is_some());

    let r = rss::finish_restore(&new).unwrap().unwrap();
    assert!(rss::pending(&new).is_none());
    assert!(r.restored.contains(&"Documents".to_string()));
    assert!(r.replaced.contains(&".config/zen".to_string()));
    assert_eq!(
        std::fs::read_to_string(new.join(".config/zen/profiles.ini")).unwrap(),
        "[Profile0]\nPath=abc.default\n"
    );
    assert_eq!(
        std::fs::read_to_string(new.join(rs::DIR).join("replaced/.config/zen/profiles.ini"))
            .unwrap(),
        "fresh"
    );
    assert_eq!(
        std::fs::read_to_string(new.join(".config/noctalia/x")).unwrap(),
        "kept"
    );
    assert!(
        new.join(".config/autostart")
            .join(rs::REPORT_AUTOSTART)
            .is_file()
    );
    assert_eq!(r.problems.len(), 1, "{:?}", r.problems);
    assert!(r.problems[0].starts_with("Music: "), "{:?}", r.problems);
    assert!(
        new.join(rs::DIR).join("staged/Music").is_dir(),
        "its copy is kept"
    );
    std::fs::set_permissions(new.join("Music"), std::fs::Permissions::from_mode(0o755)).unwrap();
    // Nothing waits: a second run does nothing.
    assert!(rss::finish_restore(&new).unwrap().is_none());

    // Put back the new system's Zen profile: they swap.
    rss::put_back(&new, ".config/zen", false).unwrap();
    assert_eq!(
        std::fs::read_to_string(new.join(".config/zen/profiles.ini")).unwrap(),
        "fresh"
    );
    assert!(
        new.join(rs::DIR)
            .join("replaced/.config/zen/profiles.ini")
            .is_file()
    );
    assert!(rss::put_back(&new, "../etc", false).is_err());

    rss::mark_seen(&new);
    assert!(
        !new.join(".config/autostart")
            .join(rs::REPORT_AUTOSTART)
            .exists()
    );
    assert!(rss::report(&new).unwrap().seen);
    rss::clear(&new).unwrap();
    assert!(!new.join(rs::DIR).exists());
}

#[test]
fn another_linux_home() {
    let t = tmp("other");
    // Ubuntu's home on another drive: @home/kyle, with its root in @.
    let mp = t.0.join("old-ssd");
    let old = mp.join("@home/kyle");
    write(&old.join("Documents/thesis.odt"), "thesis");
    write(&old.join(".bashrc"), "# bash\n");
    write(&old.join(".config/kdeglobals"), "[General]\n");
    write(&old.join(".config/plasmashellrc"), "x");
    write(&old.join(".config/niri/config.kdl"), "x");
    write(&old.join(".config/mango/config.conf"), "x");
    write(&old.join(".config/gtk-3.0/settings.ini"), "x");
    write(
        &old.join(".config/gtk-3.0/bookmarks"),
        "file:///home/kyle/Documents\n",
    );
    write(
        &old.join(".config/autostart/ubuntu-report-on-upgrade.desktop"),
        "[Desktop Entry]\nExec=/usr/share/ubuntu-report/x\n",
    );
    write(
        &old.join(".config/autostart/keep.desktop"),
        "[Desktop Entry]\nExec=sh -c true\n",
    );
    write(
        &old.join(".config/systemd/user/llama-swap.service"),
        "[Service]\nExecStart=/opt/llama/llama-swap\n",
    );
    std::fs::create_dir_all(old.join(".config/systemd/user/default.target.wants")).unwrap();
    symlink(
        "../llama-swap.service",
        old.join(".config/systemd/user/default.target.wants/llama-swap.service"),
    )
    .unwrap();
    write(
        &old.join(".var/app/app.zen_browser.zen/config/zen/profiles.ini"),
        "[Profile0]\n",
    );
    write(&old.join(".var/app/com.discordapp.Discord/config/d"), "d");
    // Its root: a Flatpak app and a dpkg list.
    let root = mp.join("@");
    std::fs::create_dir_all(root.join("var/lib/flatpak/app/com.discordapp.Discord/x86_64/stable"))
        .unwrap();
    write(
        &root.join("var/lib/flatpak/repo/config"),
        "[core]\nmode=bare-user-only\n\n[remote \"flathub\"]\nurl=https://dl.flathub.org/repo/\n",
    );
    write(
        &root.join("var/lib/dpkg/status"),
        "Package: gimp\nStatus: install ok installed\n\nPackage: libx\nStatus: install ok installed\n",
    );
    write(
        &root.join("var/lib/apt/extended_states"),
        "Package: libx\nAuto-Installed: 1\n",
    );
    write(
        &root.join("var/lib/dpkg/info/gimp.list"),
        "/usr/share/applications/gimp.desktop\n",
    );
    write(
        &root.join("usr/share/applications/gimp.desktop"),
        "[Desktop Entry]\nName=GIMP\nExec=gimp\n",
    );

    let me = t.0.join("me/kyle");
    std::fs::create_dir_all(&me).unwrap();
    let found = rss::find_homes(&mp, &me);
    assert_eq!(found.len(), 1, "{found:?}");
    let h = &found[0];
    assert_eq!(h.username, "kyle");
    assert_eq!(h.kind, Kind::OtherLinux);
    assert_eq!(h.root.as_deref(), Some(root.as_path()));

    let old_sys = rss::old_system(&h.path, h.root.as_deref());
    assert_eq!(old_sys.flatpaks.apps.len(), 1);
    assert_eq!(old_sys.flatpaks.apps[0].id, "com.discordapp.Discord");
    assert_eq!(
        old_sys.flatpaks.remotes[0].url,
        "https://dl.flathub.org/repo/"
    );
    assert_eq!(old_sys.apps, vec!["GIMP"]);

    let walk = exs::walk(&h.path, None, &Progress::default()).unwrap();
    let all: Vec<String> = walk.tops.iter().map(|t| t.name.clone()).collect();
    let p = rss::stage(
        StagePlan {
            home: me.clone(),
            kind: Kind::OtherLinux,
            source: Source::Dir {
                path: h.path.clone(),
            },
            chosen: all.clone(),
            all,
            words: h.words("Old SSD"),
            old_username: String::new(),
            list_file: t.0.join("list"),
        },
        Progress::new(),
    )
    .unwrap();
    let staged = me.join(rs::DIR).join(rs::STAGED);
    for aside in [
        ".config/kdeglobals",
        ".config/plasmashellrc",
        ".config/niri",
        ".config/mango",
        ".config/gtk-3.0/settings.ini",
        ".config/autostart/ubuntu-report-on-upgrade.desktop",
        ".config/systemd/user/llama-swap.service",
        ".config/systemd/user/default.target.wants/llama-swap.service",
    ] {
        assert!(
            p.set_aside.contains(&aside.to_string()),
            "{aside}: {:?}",
            p.set_aside
        );
        assert!(!staged.join(aside).exists(), "{aside}");
        assert!(
            std::fs::symlink_metadata(me.join(rs::DIR).join(rs::SET_ASIDE).join(aside)).is_ok(),
            "{aside}"
        );
    }
    assert!(staged.join(".config/gtk-3.0/bookmarks").is_file());
    assert!(staged.join(".config/autostart/keep.desktop").is_file());
    assert_eq!(p.moved, vec![".config/zen"]);
    assert!(
        p.entries
            .contains(&".config/autostart/keep.desktop".to_string()),
        "{:?}",
        p.entries
    );
    assert!(!p.entries.contains(&".config/autostart".to_string()));
    assert!(!p.entries.contains(&".config/systemd".to_string()));
    assert!(staged.join(".config/zen/profiles.ini").is_file());
    assert!(
        !staged
            .join(".var/app/app.zen_browser.zen/config/zen")
            .exists()
    );
    assert!(
        staged
            .join(".var/app/com.discordapp.Discord/config/d")
            .is_file()
    );
    assert_eq!(
        std::fs::read_to_string(staged.join("Documents/thesis.odt")).unwrap(),
        "thesis"
    );

    // After the restart, a set-aside setting can be put back.
    rss::write_pending(&me, &p).unwrap();
    rss::finish_restore(&me).unwrap().unwrap();
    rss::put_back(&me, ".config/niri", true).unwrap();
    assert!(me.join(".config/niri/config.kdl").is_file());
    assert!(
        !rss::report(&me)
            .unwrap()
            .pending
            .set_aside
            .contains(&".config/niri".to_string())
    );
}
