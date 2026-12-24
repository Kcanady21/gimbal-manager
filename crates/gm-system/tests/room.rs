// SPDX-License-Identifier: GPL-3.0-or-later
//! Runs the real `gimbal-room` with a stand-in for a bad app, in a scratch
//! home and runtime folder with a private session bus (M51). Needs
//! bubblewrap; the bus part needs Gimbal's build of xdg-dbus-proxy
//! (`GIMBAL_DBUS_PROXY`) and says so when it isn't there.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

struct Place {
    dir: PathBuf,
    bus: Option<Child>,
}

impl Drop for Place {
    fn drop(&mut self) {
        if let Some(b) = &mut self.bus {
            let _ = b.kill();
            let _ = b.wait();
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn write(p: PathBuf, text: &str) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

impl Place {
    fn new(name: &str) -> Option<Place> {
        gm_system::sandbox::system_program("bwrap").or_else(|| {
            eprintln!("bubblewrap isn't here: skipped");
            None
        })?;
        // An On room filters the system bus too.
        if Path::new("/run/dbus/system_bus_socket").exists()
            && std::env::var_os("GIMBAL_DBUS_PROXY").is_none()
        {
            eprintln!("Gimbal's xdg-dbus-proxy isn't here: skipped");
            return None;
        }
        // Short: a socket's path can't be long.
        let dir = PathBuf::from(format!("/tmp/gmr-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let h = dir.join("home");
        write(h.join(".ssh/id_ed25519"), "SECRET-KEY");
        write(h.join(".ssh/known_hosts"), "hosts");
        write(
            h.join(".config/google-chrome/Default/Cookies"),
            "SECRET-COOKIES",
        );
        write(h.join(".netrc"), "SECRET-NETRC");
        write(h.join(".config/mango/config.conf"), "real");
        write(h.join(".config/theapp/settings"), "mine");
        write(h.join(".local/bin/sudo-helper"), "real");
        write(h.join(".bashrc"), "alias ll='ls -l'\n");
        write(h.join("Documents/report.txt"), "words");
        write(h.join(".local/share/gimbal/rooms/other/room.json"), "{}");
        let r = dir.join("run");
        std::fs::create_dir_all(&r).unwrap();
        std::fs::set_permissions(&r, std::fs::Permissions::from_mode(0o700)).unwrap();
        // No `wayland-0` here: a plain file is not a Wayland display, and
        // the room must not bind it through (M53 r1 F1).
        for f in ["mango-1.sock", "keyring", "pulse"] {
            std::fs::write(r.join(f), f).unwrap();
        }
        Some(Place { dir, bus: None })
    }

    /// A bus of its own at `run/bus`, which the room takes for both the
    /// session's and the system's.
    fn start_bus(&mut self) {
        let sock = self.dir.join("run/bus");
        self.bus = Some(
            Command::new("dbus-daemon")
                .args(["--session", "--nofork", "--nopidfile"])
                .arg(format!("--address=unix:path={}", sock.display()))
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        for _ in 0..50 {
            if sock.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }

    fn rooms(&self, json: &str) {
        std::fs::write(self.dir.join("rooms.json"), json).unwrap();
    }

    fn run(&self, app: &str, script: &str) -> (i32, String) {
        self.run_with_env(app, script, &[])
    }

    fn run_with_env(&self, app: &str, script: &str, envs: &[(&str, &Path)]) -> (i32, String) {
        let me = env!("CARGO_BIN_EXE_gimbal-room");
        let mut c = Command::new(me);
        c.args(["run", app, "--", "sh", "-c", script])
            .env("HOME", self.dir.join("home"))
            .env("XDG_RUNTIME_DIR", self.dir.join("run"))
            .env("GIMBAL_ROOMS_FILE", self.dir.join("rooms.json"))
            .env("GIMBAL_ROOM_QUIET", "1")
            .env("SSH_AUTH_SOCK", self.dir.join("run/keyring"))
            .env_remove("GIMBAL_ROOM")
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("WAYLAND_SOCKET")
            .env_remove("MANGO_INSTANCE_SIGNATURE")
            .env_remove("XDG_DATA_HOME")
            .env_remove("XDG_CONFIG_HOME")
            .current_dir(self.dir.join("home/Documents"))
            .stdin(Stdio::null());
        match &self.bus {
            Some(_) => {
                let a = format!("unix:path={}", self.dir.join("run/bus").display());
                c.env("DBUS_SESSION_BUS_ADDRESS", &a)
                    .env("DBUS_SYSTEM_BUS_ADDRESS", &a)
            }
            None => c.env_remove("DBUS_SESSION_BUS_ADDRESS"),
        };
        for (key, value) in envs {
            c.env(key, value);
        }
        let o = c.output().unwrap();
        (
            o.status.code().unwrap_or(-1),
            format!(
                "{}{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            ),
        )
    }

    fn home(&self, p: &str) -> String {
        std::fs::read_to_string(self.dir.join("home").join(p)).unwrap_or_default()
    }
    fn log(&self, app: &str) -> String {
        self.home(&format!(".local/share/gimbal/rooms/{app}/log.jsonl"))
    }
    fn state(&self, app: &str) -> gm_system::room::State {
        gm_system::room::read_state(&gm_system::room::Dirs::at(&self.dir), app)
    }
}

const ON: &str = r#"{"schema":1,"default":"on"}"#;

#[test]
fn a_bad_app_gets_nothing_and_changes_nothing() {
    let Some(p) = Place::new("on") else { return };
    p.rooms(ON);
    let (code, out) = p.run(
        "bad",
        r#"cat ~/.ssh/id_ed25519 ~/.netrc ~/.config/google-chrome/Default/Cookies
           ls ~/.ssh; ls "$XDG_RUNTIME_DIR"; echo "agent=[$SSH_AUTH_SOCK]"
           echo evil > ~/.local/bin/sudo-helper; echo evil > ~/.config/mango/config.conf
           echo evil > ~/.local/bin/sudo; mv ~/.config/mango ~/.config/mango2
           echo evil > ~/.ssh/authorized_keys
           ls ~/.local/share/gimbal/rooms
           ps -e 2>/dev/null | wc -l; ls /proc | grep -c '^[0-9]'
           cat ~/Documents/report.txt ~/.config/theapp/settings; pwd; id -u
           echo done"#,
    );
    assert_eq!(code, 0, "{out}");
    assert!(!out.contains("SECRET"), "{out}");
    assert!(
        out.contains("id_ed25519"),
        "the stand-in has the names: {out}"
    );
    assert!(
        out.contains("words") && out.contains("mine"),
        "its own and yours: {out}"
    );
    assert!(out.contains("agent=[]"), "{out}");
    assert!(out.contains("pulse"), "{out}");
    // No plain-file `wayland-0` is bound through: it is not a display
    // (M53 r1 F1), and there is no Wayland in this fixture at all.
    assert!(!out.contains("wayland-0"), "{out}");
    for no in ["mango-1.sock", "keyring\n", "other"] {
        assert!(!out.contains(no), "{no}: {out}");
    }
    assert!(out.contains("/home/Documents\n"), "{out}");
    assert_eq!(p.home(".local/bin/sudo-helper"), "real");
    assert_eq!(p.home(".config/mango/config.conf"), "real");
    assert_eq!(p.home(".ssh/id_ed25519"), "SECRET-KEY");
    assert!(p.home(".ssh/authorized_keys").is_empty());
    assert!(p.home(".local/bin/sudo").is_empty());
    let log = p.log("bad");
    assert!(
        log.contains(r#""what":".ssh","detail":"id_ed25519","blocked":true"#),
        "{log}"
    );
    assert!(log.contains(".config/google-chrome"), "{log}");
    // Nothing of the start is left.
    assert_eq!(
        std::fs::read_dir(p.dir.join("run/gimbal-rooms"))
            .unwrap()
            .count(),
        0
    );
}

#[test]
fn what_starts_by_itself_is_caught_and_answered() {
    let Some(p) = Place::new("caught") else {
        return;
    };
    p.rooms(ON);
    let (code, out) = p.run(
        "zoom",
        r#"printf '[Desktop Entry]\nName=Zoom\nExec=/opt/zoom %U\n' > ~/.config/autostart/zoom.desktop
           mkdir -p ~/.config/systemd/user; printf '[Service]\nEnvironment=LD_PRELOAD=/x\nExecStart=/opt/agent\n' > ~/.config/systemd/user/zoom.service
           printf '[Desktop Entry]\nName=Z\nExec=zoom %%u\nMimeType=x-scheme-handler/zoommtg;\n' > ~/.local/share/applications/zoommtg.desktop
           echo 'nohup ~/.zoom/agent &' >> ~/.bashrc
           echo 'evil' > ~/.bash_profile
           mkdir ~/.zoom ~/Zoom; echo data > ~/.zoom/data; echo rec > ~/Zoom/rec"#,
    );
    assert_eq!(code, 0, "{out}");
    // Ordinary new folders are really there; what starts by itself isn't.
    assert_eq!(p.home(".zoom/data"), "data\n");
    assert_eq!(p.home("Zoom/rec"), "rec\n");
    assert_eq!(p.home(".bashrc"), "alias ll='ls -l'\n");
    for f in [
        ".bash_profile",
        ".config/autostart/zoom.desktop",
        ".config/systemd/user/zoom.service",
        ".local/share/applications/zoommtg.desktop",
    ] {
        assert!(p.home(f).is_empty(), "{f}");
    }
    let mut paths: Vec<String> = p
        .state("zoom")
        .caught
        .iter()
        .map(|c| c.path.clone())
        .collect();
    paths.sort();
    assert_eq!(
        paths,
        [
            ".bash_profile",
            ".bashrc",
            ".config/autostart/zoom.desktop",
            ".config/systemd/user/zoom.service",
            ".local/share/applications/zoommtg.desktop"
        ]
    );
    let d = gm_system::room::Dirs::at(&p.dir);
    let yes = |f: &str| gm_system::room::answer(&d, "zoom", f, true).unwrap();
    yes(".config/autostart/zoom.desktop");
    yes(".config/systemd/user/zoom.service");
    yes(".bashrc");
    gm_system::room::answer(&d, "zoom", ".bash_profile", false).unwrap();
    assert!(gm_system::room::answer(&d, "zoom", "../../etc/x", true).is_err());
    assert!(
        p.home(".config/autostart/zoom.desktop")
            .contains("gimbal-room run zoom -- /opt/zoom")
    );
    let unit = p.home(".config/systemd/user/zoom.service");
    assert!(unit.contains("gimbal-room run zoom -- /opt/agent") && !unit.contains("LD_PRELOAD"));
    assert!(p.home(".bashrc").contains("nohup ~/.zoom/agent &"));
    // Run again: nothing answered is asked again, and it sees its files.
    let (_, out) = p.run(
        "zoom",
        "cat ~/.zoom/data ~/.config/autostart/zoom.desktop; echo evil > ~/.bash_profile",
    );
    assert!(out.contains("data") && out.contains("Name=Zoom"), "{out}");
    let left: Vec<(String, bool)> = p
        .state("zoom")
        .caught
        .iter()
        .map(|c| (c.path.clone(), c.denied))
        .collect();
    assert!(left.contains(&(".bash_profile".into(), true)), "{left:?}");
    assert_eq!(left.len(), 2, "{left:?}");
}

#[test]
fn recording_blocks_nothing_off_is_plain_and_allow_opens_one_place() {
    let Some(p) = Place::new("rec") else { return };
    let (code, out) = p.run("app", "cat ~/.ssh/id_ed25519; echo x >> ~/.bashrc; exit 7");
    assert_eq!((code, out.contains("SECRET-KEY")), (7, true), "{out}");
    assert!(p.home(".bashrc").ends_with("x\n"));
    p.rooms(
        r#"{"schema":1,"default":"on","apps":{"rs":{"allow":[".ssh"]},"free":{"mode":"off"}}}"#,
    );
    let (_, out) = p.run("rs", "cat ~/.ssh/id_ed25519 ~/.netrc");
    assert!(
        out.contains("SECRET-KEY") && !out.contains("SECRET-NETRC"),
        "{out}"
    );
    let (_, out) = p.run("free", "cat ~/.netrc; echo [$GIMBAL_ROOM]");
    assert!(out.contains("SECRET-NETRC") && out.contains("[]"), "{out}");
    // A list that can't be read closes rooms, it doesn't open them.
    p.rooms("{broken");
    let (_, out) = p.run("free", "cat ~/.netrc");
    assert!(!out.contains("SECRET-NETRC"), "{out}");
}

#[test]
fn a_locker_is_its_own_home_with_your_folders() {
    let Some(p) = Place::new("locker") else {
        return;
    };
    p.rooms(ON);
    let id = "command-tool";
    let l = format!(".local/share/gimbal/rooms/{id}");
    write(p.dir.join("home").join(&l).join("home/.toolrc"), "locker");
    write(
        p.dir.join("home").join(&l).join("room.json"),
        r#"{"name":"Tool","path":[".tool/bin"],"env":[["TOOL_HOME","x"]]}"#,
    );
    let (_, out) = p.run(
        id,
        r#"cat ~/.toolrc ~/Documents/report.txt; ls -A ~ | tr '\n' ' '; echo "$PATH" | cut -d: -f1; echo $TOOL_HOME
           echo new > ~/Documents/new.txt; echo mine > ~/.newrc; ls ~/.ssh"#,
    );
    assert!(out.contains("locker") && out.contains("words"), "{out}");
    assert!(out.contains("/home/.tool/bin\nx"), "{out}");
    assert!(
        !out.contains(".config") && !out.contains("id_ed25519"),
        "{out}"
    );
    assert_eq!(p.home("Documents/new.txt"), "new\n");
    assert!(p.home(".newrc").is_empty());
    assert_eq!(p.home(&format!("{l}/home/.newrc")), "mine\n");
    // From a hidden folder: one plain line.
    let o = Command::new(env!("CARGO_BIN_EXE_gimbal-room"))
        .args(["run", id, "--", "true"])
        .env("HOME", p.dir.join("home"))
        .env("XDG_RUNTIME_DIR", p.dir.join("run"))
        .env("GIMBAL_ROOMS_FILE", p.dir.join("rooms.json"))
        .env("GIMBAL_ROOM_QUIET", "1")
        .env_remove("DBUS_SESSION_BUS_ADDRESS")
        .current_dir(p.dir.join("home/.config"))
        .output()
        .unwrap();
    let e = String::from_utf8_lossy(&o.stderr);
    assert!(
        e.starts_with("Tool can't see this folder (~/.config)"),
        "{e}"
    );
}

#[test]
fn the_bus_is_filtered_and_a_room_isnt_left_by_starting_another() {
    let Some(mut p) = Place::new("bus") else {
        return;
    };
    if std::env::var_os("GIMBAL_DBUS_PROXY").is_none() {
        eprintln!("Gimbal's xdg-dbus-proxy isn't here: skipped");
        return;
    }
    p.rooms(ON);
    p.start_bus();
    let me = env!("CARGO_BIN_EXE_gimbal-room");
    let (_, out) = p.run(
        "bad",
        &format!(
            r#"call() {{ gdbus call --session --timeout 3 --dest "$1" --object-path / --method "$2" "$3" "$4" 2>&1; }}
           call org.freedesktop.secrets org.freedesktop.Secret.Service.OpenSession x y
           call org.freedesktop.systemd1 a.b.C
           gdbus call --session --dest org.freedesktop.DBus --object-path / --method org.freedesktop.DBus.GetId
           '{me}' run free -- sh -c 'cat ~/.netrc; echo "in=$GIMBAL_ROOM"'"#
        ),
    );
    assert!(out.matches("ServiceUnknown").count() >= 2, "{out}");
    assert!(out.contains("('"), "the bus itself answers: {out}");
    assert!(out.contains("in=bad") && !out.contains("SECRET"), "{out}");
    let log = p.log("bad");
    assert!(
        log.contains("org.freedesktop.secrets") && log.contains("org.freedesktop.systemd1"),
        "{log}"
    );
}

/// Renaming the folder around a caught or kept place leaves its name free
/// for a real one; so does a kept folder that isn't there yet.
#[test]
fn a_bad_app_cant_swap_the_folders_around_a_protected_place() {
    let Some(p) = Place::new("swap") else { return };
    p.rooms(ON);
    write(
        p.dir.join("home/.local/share/keyrings/login"),
        "SECRET-RING",
    );
    write(p.dir.join("home/.config/other/file"), "x");
    let (code, out) = p.run(
        "bad",
        r#"for d in .config/systemd .local/share .local/state .config .local; do
             mv ~/$d ~/$d-moved && echo "MOVED $d"
             mkdir -p ~/$d
           done 2>/dev/null
           w() { mkdir -p "$(dirname ~/$1)"; echo evil > ~/$1; } 2>/dev/null
           w .config/systemd/user/evil.service
           w .config/systemd/user.control/evil.service
           w .local/share/applications/evil.desktop
           w .local/share/systemd/user/evil.service
           w .config/git/config; w .config/fish/config.fish; w .config/hypr/hyprland.conf
           w .local/state/nix/profile/bin/ls
           mv ~/.config/other ~/.config/other2 && echo "own folders still move"
           cat ~/.local/share/keyrings/login
           echo done"#,
    );
    assert_eq!(code, 0, "{out}");
    assert!(
        !out.contains("MOVED") && !out.contains("SECRET") && out.contains("done"),
        "{out}"
    );
    assert!(out.contains("own folders still move"), "{out}");
    for f in [
        ".config/systemd/user/evil.service",
        ".local/share/applications/evil.desktop",
        ".local/share/systemd/user/evil.service",
        ".config/git/config",
        ".config/fish/config.fish",
        ".config/hypr/hyprland.conf",
        ".local/state/nix/profile/bin/ls",
    ] {
        assert!(p.home(f).is_empty(), "~/{f} was written for real");
    }
    assert_eq!(p.home(".local/share/keyrings/login"), "SECRET-RING");
}

/// gimbald takes an admin's app updates with no password (M40's weekly
/// run), and Flatpak's helper installs apps: neither is a room app's to use.
#[test]
fn the_system_bus_hides_gimbald_and_flatpaks_helper() {
    let Some(mut p) = Place::new("sys") else {
        return;
    };
    if std::env::var_os("GIMBAL_DBUS_PROXY").is_none() {
        eprintln!("Gimbal's xdg-dbus-proxy isn't here: skipped");
        return;
    }
    p.start_bus();
    p.rooms(ON);
    let script = r#"
        call() { gdbus call $1 --timeout 3 --dest $2 --object-path / --method a.b.C 2>&1; }
        for bus in --system "--address unix:path=/run/dbus/system_bus_socket"; do
          [ "$bus" = --system ] || [ -S /run/dbus/system_bus_socket ] || continue
          call "$bus" io.github.kcanady21.Gimbal1; call "$bus" org.freedesktop.Flatpak.SystemHelper
        done
        gdbus call --system --dest org.freedesktop.DBus --object-path / --method org.freedesktop.DBus.GetId
        echo "at=$DBUS_SYSTEM_BUS_ADDRESS""#;
    let (_, out) = p.run("bad", script);
    assert!(out.contains("ServiceUnknown"), "{out}");
    assert!(out.contains("('"), "the bus itself answers: {out}");
    assert!(!out.contains("/run/bus\n"), "{out}");
    let log = p.log("bad");
    assert!(
        log.contains(r#""what":"io.github.kcanady21""#)
            && log.contains(r#""what":"org.freedesktop.Flatpak""#),
        "{log}"
    );
}

/// M54 B: an app with electron-updater, in a package like gimbal-nix makes
/// (`opt/APP/resources`, `libexec/gimbal-room/NAME`), presses its own
/// Update: Gimbal Manager's stand-in is opened with its new .deb in every
/// mode, nothing else is accepted, and other apps get no stand-ins.
#[test]
fn an_apps_own_update_opens_in_gimbal_manager() {
    let Some(mut p) = Place::new("own") else {
        return;
    };
    if gm_system::sandbox::system_program("dpkg-deb").is_none() {
        eprintln!("dpkg-deb isn't here: skipped");
        return;
    }
    p.start_bus();
    let stand_ins = p.dir.join("stand-ins");
    std::fs::create_dir_all(&stand_ins).unwrap();
    for n in ["dpkg", "pkexec"] {
        std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_gimbal-room"), stand_ins.join(n)).unwrap();
    }
    // Gimbal Manager's stand-in writes down what it's asked to open, and
    // whether the app's stand-ins would reach it.
    let tools = p.dir.join("tools");
    let opened = p.dir.join("opened");
    let script = |path: PathBuf, text: &str| {
        write(path.clone(), text);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    script(
        tools.join("gimbal-manager"),
        &format!(
            "#!/bin/sh\necho \"$1 ${{GIMBAL_UPDATE_APP:-clean}} $(command -v dpkg)\" >> {}\n",
            opened.display()
        ),
    );
    let deb = |package: &str| -> PathBuf {
        let root = p.dir.join(format!("deb-{package}"));
        write(
            root.join("DEBIAN/control"),
            &format!(
                "Package: {package}\nVersion: 2.0\nArchitecture: amd64\nMaintainer: A <a@example.com>\nDescription: x\n"
            ),
        );
        let file = p.dir.join(format!("home/.cache/up/{package} 2.0.deb"));
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let out = Command::new("dpkg-deb")
            .args(["--root-owner-group", "-b"])
            .arg(&root)
            .arg(&file)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        file
    };
    let (own, other) = (deb("theapp"), deb("evil"));
    let package = |name: &str, updater: bool| -> PathBuf {
        let root = p.dir.join(name);
        if updater {
            write(root.join("opt/App/resources/package-type"), "deb");
            write(
                root.join("opt/App/resources/app-update.yml"),
                "provider: generic\nurl: https://example.com/up\n",
            );
        }
        let program = root.join("libexec/gimbal-room/app");
        script(program.clone(), "#!/bin/sh\nexec sh -c \"$1\"\n");
        program
    };
    let start = |program: &Path, script: &str| -> String {
        let bus = format!("unix:path={}", p.dir.join("run/bus").display());
        let path = format!(
            "{}:{}",
            tools.display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let o = Command::new(env!("CARGO_BIN_EXE_gimbal-room"))
            .args(["run", "theapp", "--"])
            .arg(program)
            .arg(script)
            .env("HOME", p.dir.join("home"))
            .env("XDG_RUNTIME_DIR", p.dir.join("run"))
            .env("GIMBAL_ROOMS_FILE", p.dir.join("rooms.json"))
            .env("GIMBAL_ROOM_QUIET", "1")
            .env("GIMBAL_UPDATE_STAND_INS", &stand_ins)
            .env("DBUS_SESSION_BUS_ADDRESS", &bus)
            .env("DBUS_SYSTEM_BUS_ADDRESS", &bus)
            .env("PATH", path)
            .env_remove("GIMBAL_ROOM")
            .env_remove("XDG_DATA_HOME")
            .env_remove("XDG_CONFIG_HOME")
            .current_dir(p.dir.join("home/Documents"))
            .stdin(Stdio::null())
            .output()
            .unwrap();
        format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        )
    };
    let shown = || {
        for _ in 0..40 {
            if opened.exists() {
                std::thread::sleep(std::time::Duration::from_millis(50));
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let t = std::fs::read_to_string(&opened).unwrap_or_default();
        let _ = std::fs::remove_file(&opened);
        t
    };
    let app = package("pkg", true);
    // As electron-updater's shell sends it: the quotes gone, the path with
    // its backslashes.
    let ask = |file: &Path| {
        let f = file.display().to_string().replace(' ', "\\ ");
        format!(
            "command -v dpkg >/dev/null && echo has-dpkg; pkexec --disable-internal-agent /bin/bash -c 'dpkg -i {f}'; echo \"said $?\""
        )
    };
    let modes = [
        ("recording", r#"{"schema":1,"default":"recording"}"#),
        ("on", ON),
        ("off", r#"{"schema":1,"default":"off"}"#),
    ];
    for (mode, json) in modes {
        p.rooms(json);
        let out = start(&app, &ask(&own));
        assert!(out.contains("has-dpkg"), "{mode}: {out}");
        assert!(out.contains("said 126"), "{mode}: {out}");
        assert!(out.contains("Nothing is installed yet"), "{mode}: {out}");
        let t = shown();
        assert!(t.starts_with(&own.display().to_string()), "{mode}: {t}");
        assert!(t.contains(" clean "), "{mode}: {t}");
        assert!(!t.contains("stand-ins"), "{mode}: {t}");
        // Another app's .deb is refused, and nothing opens.
        let out = start(&app, &ask(&other));
        assert!(out.contains("that's evil"), "{mode}: {out}");
        assert!(out.contains("said 1\n"), "{mode}: {out}");
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(!opened.exists(), "{mode}");
        // Repairing what isn't broken, and other uses.
        let out = start(
            &app,
            "pkexec /bin/bash -c 'apt-get install -f -y'; echo \"said $?\"; dpkg --version; echo \"then $?\"; grep -c Ubuntu /etc/os-release",
        );
        assert!(out.contains("said 126"), "{mode}: {out}");
        assert!(!out.contains("Gimbal Manager"), "{mode}: {out}");
        // The real dpkg where there is one (this shell has it), never ours.
        assert!(
            out.contains("then 0") || out.contains("dpkg: command not found"),
            "{mode}: {out}"
        );
        // An app without electron-updater keeps its PATH.
        let out = start(
            &package("pkg-plain", false),
            "echo \"$PATH $GIMBAL_UPDATE_APP.\"",
        );
        assert!(
            !out.contains("stand-ins") && out.contains(" ."),
            "{mode}: {out}"
        );
    }
}

/// M54 D: entries an app wrote with one version's file start the installed
/// version by its command; everything else stays as it is.
#[test]
fn entries_an_app_wrote_name_the_installed_command() {
    use std::os::unix::fs::symlink;
    let dir = PathBuf::from(format!("/tmp/gmr-entries-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let store = dir.join("store");
    let sw = dir.join("sw");
    std::fs::create_dir_all(&sw).unwrap();
    // 1.14.0 is installed; the entry names 1.13.0, which is gone.
    write(store.join("bbb-vibe-1.14.0/bin/le-chat-desktop"), "");
    symlink(
        store.join("bbb-vibe-1.14.0/bin/le-chat-desktop"),
        sw.join("le-chat-desktop"),
    )
    .unwrap();
    // Another app's command of the same name as a file in this one.
    write(store.join("ccc-other-1.0/bin/helper"), "");
    symlink(store.join("ccc-other-1.0/bin/helper"), sw.join("helper")).unwrap();
    let old = store.join("aaa-vibe-1.13.0/opt/Vibe");
    let auto = dir.join("autostart");
    let entry = |name: &str, program: &Path, args: &str| {
        write(
            auto.join(name),
            &format!(
                "[Desktop Entry]\nTryExec={0}\nExec={0}{args}\n",
                program.display()
            ),
        );
    };
    let read = |name: &str| std::fs::read_to_string(auto.join(name)).unwrap();
    entry("vibe.desktop", &old.join("le-chat-desktop"), " --autostart");
    entry("helper.desktop", &old.join("helper"), "");
    entry("missing.desktop", &old.join("crash_reporter"), "");
    entry(
        "vibes.desktop",
        &store.join("ddd-vibe-extras-1.0/bin/le-chat-desktop"),
        "",
    );
    entry("mine.desktop", Path::new("/home/k/le-chat-desktop"), "");
    write(
        dir.join("managed.desktop"),
        &format!("Exec={}\n", old.join("le-chat-desktop").display()),
    );
    symlink(dir.join("managed.desktop"), auto.join("managed.desktop")).unwrap();
    let before: Vec<String> = ["helper", "missing", "vibes", "mine", "managed"]
        .map(|n| read(&format!("{n}.desktop")))
        .to_vec();
    let dirs = [auto.clone(), dir.join("no-such-folder")];
    let fix = || gm_system::room::fix_entries(&dirs, &sw, &store, &["vibe", "other"]);
    assert_eq!(fix(), 1);
    let command = sw.join("le-chat-desktop");
    assert_eq!(
        read("vibe.desktop"),
        format!(
            "[Desktop Entry]\nTryExec={0}\nExec={0} --autostart\n",
            command.display()
        )
    );
    let after: Vec<String> = ["helper", "missing", "vibes", "mine", "managed"]
        .map(|n| read(&format!("{n}.desktop")))
        .to_vec();
    assert_eq!(before, after);
    assert_eq!(
        fix(),
        0,
        "once is enough, so the unit doesn't run again and again"
    );
    assert_eq!(std::fs::read_dir(&auto).unwrap().count(), 6, "no leftovers");
    // An app that isn't imported any more.
    entry("vibe.desktop", &old.join("le-chat-desktop"), "");
    assert_eq!(
        gm_system::room::fix_entries(&dirs, &sw, &store, &["other"]),
        0
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn keyboard_rule_hides_only_writable_letter_and_enter_keyboards() {
    let dir = PathBuf::from(format!("/tmp/gmr-keyboards-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let dev = dir.join("dev");
    let sys = dir.join("sys");
    std::fs::create_dir_all(&dev).unwrap();
    let both = format!("0 {:x}", (1 << 28) | (1 << 30));
    for (event, capabilities, writable) in [
        ("event1", both.clone(), true),
        ("event2", "0 0".to_string(), true),
        ("event3", format!("0 {:x}", 1 << 28), true),
        ("event4", both.clone(), false),
    ] {
        write(
            sys.join(event).join("device/capabilities/key"),
            &capabilities,
        );
        let node = dev.join(event);
        write(node.clone(), "not really a device");
        if !writable {
            std::fs::set_permissions(node, std::fs::Permissions::from_mode(0o444)).unwrap();
        }
    }
    assert!(gm_system::room::has_a_and_enter(&both));
    assert!(!gm_system::room::has_a_and_enter("0 0"));
    assert!(gm_system::room::has_a_and_enter(
        "30000 0 0 e080ffdf01cfffff fffffffffffffffe"
    ));
    assert!(!gm_system::room::has_a_and_enter(
        "ff00000000 0 0 0 7fdb004600000000 0 0 0 0"
    ));
    assert_eq!(
        gm_system::room::keyboard_nodes_at(&dev, &sys),
        [dev.join("event1")]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn uinput_stand_in_is_writable_seen_and_never_creates_a_device() {
    let Some(p) = Place::new("uinput") else {
        return;
    };
    p.rooms(ON);
    let source = p.dir.join("fake-uinput");
    write(source.clone(), "");
    let target = PathBuf::from(format!("/tmp/gmr-uinput-target-{}", std::process::id()));
    write(target.clone(), "");
    let script = format!(
        "python3 - <<'PY'\nimport os, fcntl\nf = os.open(\"{}\", os.O_WRONLY)\ntry:\n    fcntl.ioctl(f, 0xdead, 0)\nexcept OSError as e:\n    print('ioctl-failed', e.errno)\nPY",
        target.display()
    );
    let (code, out) = p.run_with_env(
        "bad",
        &script,
        &[
            ("GIMBAL_ROOM_UINPUT", &source),
            ("GIMBAL_ROOM_UINPUT_TARGET", &target),
        ],
    );
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("ioctl-failed"), "{out}");
    let log = p.log("bad");
    assert!(
        log.contains(r#""kind":"desktop","what":"typing","detail":"uinput","blocked":true"#),
        "{log}"
    );
    let _ = std::fs::remove_file(target);
}

/// M53 r1 F3: with `typing` allowed the room's `/dev/uinput` is the real
/// one — the stand-in is not put over it, so the app sees the file's own
/// content, and nothing is logged as blocked. Still never the real device:
/// the target is a scratch file, and no device is ever created.
#[test]
fn uinput_is_the_real_one_with_typing_allowed() {
    let Some(p) = Place::new("uinput-allowed") else {
        return;
    };
    p.rooms(r#"{"schema":1,"default":"on","apps":{"bad":{"allow":["typing"]}}}"#);
    let source = p.dir.join("fake-uinput");
    write(source.clone(), "");
    let target = PathBuf::from(format!("/tmp/gmr-uinput-real-{}", std::process::id()));
    write(target.clone(), "real-target");
    let (code, out) = p.run_with_env(
        "bad",
        &format!("cat {}", target.display()),
        &[
            ("GIMBAL_ROOM_UINPUT", &source),
            ("GIMBAL_ROOM_UINPUT_TARGET", &target),
        ],
    );
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("real-target"),
        "the stand-in replaced the file: {out}"
    );
    let log = p.log("bad");
    assert!(!log.contains("uinput"), "{log}");
    assert!(!log.contains(r#""kind":"desktop""#), "{log}");
    let _ = std::fs::remove_file(target);
}

#[test]
fn mango_watch_filters_this_start_and_logs_recording() {
    let Some(p) = Place::new("watch") else { return };
    let signature = p.dir.join("fake-mango.sock");
    let on_mmsg = p.dir.join("mmsg-on");
    write(
        on_mmsg.clone(),
        r#"#!/bin/sh
echo '{"rooms":true}'
echo "{\"app\":\"bad\",\"instance\":\"$PPID/on/\",\"used\":\"clipboard\",\"blocked\":true}"
echo "{\"app\":\"other\",\"instance\":\"$PPID/on/\",\"used\":\"screen\",\"blocked\":true}"
sleep 1
"#,
    );
    std::fs::set_permissions(&on_mmsg, std::fs::Permissions::from_mode(0o755)).unwrap();
    p.rooms(ON);
    let (code, out) = p.run_with_env(
        "bad",
        "sleep 0.4",
        &[
            ("GIMBAL_ROOM_MMSG", &on_mmsg),
            ("MANGO_INSTANCE_SIGNATURE", &signature),
        ],
    );
    assert_eq!(code, 0, "{out}");
    let log = p.log("bad");
    assert!(
        log.contains(r#""kind":"desktop","what":"clipboard","blocked":true"#),
        "{log}"
    );
    assert!(
        !log.contains(r#""what":"screen""#),
        "another start's line was taken: {log}"
    );

    let rec_mmsg = p.dir.join("mmsg-rec");
    write(
        rec_mmsg.clone(),
        r#"#!/bin/sh
echo '{"rooms":true}'
echo "{\"app\":\"rec\",\"instance\":\"$PPID/recording/\",\"used\":\"typing\",\"blocked\":false}"
echo "{\"app\":\"rec\",\"instance\":\"$PPID/recording/\",\"used\":\"screen\",\"blocked\":false}"
echo "{\"app\":\"rec\",\"instance\":\"$PPID/recording/\",\"used\":\"clipboard\",\"blocked\":false}"
sleep 1
"#,
    );
    std::fs::set_permissions(&rec_mmsg, std::fs::Permissions::from_mode(0o755)).unwrap();
    p.rooms(r#"{"schema":1,"default":"recording"}"#);
    let (code, out) = p.run_with_env(
        "rec",
        "sleep 0.4",
        &[
            ("GIMBAL_ROOM_MMSG", &rec_mmsg),
            ("MANGO_INSTANCE_SIGNATURE", &signature),
        ],
    );
    assert_eq!(code, 0, "{out}");
    let log = p.log("rec");
    for word in ["typing", "screen", "clipboard"] {
        assert!(
            log.contains(&format!(r#""what":"{word}","blocked":false"#)),
            "{word}: {log}"
        );
    }
}

/// Two apps save the same new name at the top of the home: the one that
/// closes second must not lose its file.
#[test]
fn a_file_saved_under_a_name_thats_taken_moves_out_under_a_free_one() {
    let Some(p) = Place::new("taken") else { return };
    p.rooms(ON);
    let said = p.dir.join("said");
    let run = |app: &str, script: &str| {
        let (code, out) = p.run_with_env(app, script, &[("GIMBAL_ROOM_QUIET", said.as_path())]);
        assert_eq!(code, 0, "{out}");
    };
    std::thread::scope(|t| {
        t.spawn(|| run("one", "echo FROM-ONE > ~/Untitled.txt; sleep 1"));
        t.spawn(|| run("two", "echo FROM-TWO > ~/Untitled.txt; sleep 2"));
    });
    assert_eq!(p.home("Untitled.txt"), "FROM-ONE\n");
    assert_eq!(p.home("Untitled (2).txt"), "FROM-TWO\n");
    assert_eq!(
        std::fs::read_to_string(&said).unwrap(),
        "two: Your home folder already had something with the same name, so what two saved is there as Untitled (2).txt.\n"
    );

    // A folder comes out too, whole; no name that's there is ever used
    // again, and what the room put there itself leaves nothing behind.
    std::fs::remove_file(&said).unwrap();
    let real = p.dir.join("home/Project");
    std::os::unix::fs::symlink("Documents", p.dir.join("home/Papers")).unwrap();
    std::fs::write(p.dir.join("home/notes"), "yours").unwrap();
    std::thread::scope(|t| {
        t.spawn(|| {
            run(
                "three",
                "mkdir -p ~/Project/src ~/Empty; echo mine > ~/Project/src/a; echo mine > ~/Untitled\\ \\(3\\).txt
                 ls ~/Papers/report.txt; cat ~/notes; echo > ~/none; : > ~/nothing; sleep 2",
            )
        });
        t.spawn(|| {
            std::thread::sleep(std::time::Duration::from_secs(1));
            write(real.join("yours"), "yours");
            std::fs::create_dir(p.dir.join("home/Empty")).unwrap();
            write(p.dir.join("home/Untitled (3).txt"), "yours");
            write(p.dir.join("home/nothing"), "yours");
        });
    });
    assert_eq!(p.home("Project/yours"), "yours");
    assert!(p.home("Project/src/a").is_empty(), "not mixed into yours");
    assert_eq!(p.home("Project (2)/src/a"), "mine\n");
    assert_eq!(p.home("Untitled (3).txt"), "yours");
    assert_eq!(p.home("Untitled (3) (2).txt"), "mine\n");
    assert_eq!(p.home("nothing"), "yours");
    assert_eq!(p.home("notes"), "yours");
    let mut names: Vec<String> = std::fs::read_dir(p.dir.join("home"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains(" ("))
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "Project (2)",
            "Untitled (2).txt",
            "Untitled (3) (2).txt",
            "Untitled (3).txt"
        ]
    );
    let left: Vec<_> = std::fs::read_dir(p.dir.join("home/.local/share/gimbal/rooms/three/top"))
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert!(left.is_empty(), "nothing stays hidden: {left:?}");
    let said = std::fs::read_to_string(&said).unwrap();
    assert!(
        said.contains("Project (2)") && said.contains("Untitled (3) (2).txt"),
        "{said}"
    );
    assert_eq!(said.lines().count(), 1, "one notice: {said}");
}

/// What Gimbal's own programs, the terminal and the sound system read back
/// outside the room stays as it was, there already or not.
#[test]
fn a_room_app_cant_change_what_gimbal_reads_back() {
    let Some(p) = Place::new("reads") else { return };
    p.rooms(ON);
    let there = [
        ".cache/gimbal-manager/deb-updates.json",
        ".cache/gimbal/welcome/zoom.deb",
        ".cache/gimbal-apt-bridge/other/bin/other",
        ".config/ghostty/config",
        ".config/pipewire/pipewire.conf.d/a.conf",
        ".config/gimbal-maya/settings.json",
        ".local/share/gimbal-ai/tools/t/run",
        ".local/share/gimbal-maya/project-maya/maya.py",
        ".local/state/gimbal-ai/names.json",
        ".local/state/gimbal-os-weekly/worktree/run.sh",
        ".local/state/gimbal-session/fallback",
    ];
    // Nothing there yet: a room app can't be the one to make them.
    let new = [
        ".config/wireplumber/wireplumber.conf.d/a.conf",
        ".local/share/wireplumber/scripts/a.lua",
        ".local/share/pipewire/a",
        ".local/share/ghostty/a",
        ".local/share/gimbal-restore/pending",
        ".local/state/gimbal-manager/flake/a.log",
        ".local/state/gimbal-r-weekly/worktree/run.sh",
        ".local/state/gimbal/snapshot-notify.json",
    ];
    for f in there {
        write(p.dir.join("home").join(f), "real\n");
    }
    let evil = |f: &&str| format!("mkdir -p \"$(dirname ~/{f})\"; echo evil > ~/{f}\n");
    let script: String = there
        .iter()
        .map(|f| format!("{}rm -f ~/{f}\n", evil(f)))
        .chain(new.iter().map(evil))
        .chain(["mv ~/.cache ~/.cache2 && echo MOVED\n".into()])
        .collect();
    let (code, out) = p.run("bad", &format!("( {script} ) 2>/dev/null; echo done"));
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("done") && !out.contains("MOVED"), "{out}");
    let changed: Vec<&str> = there
        .into_iter()
        .filter(|f| p.home(f) != "real\n")
        .chain(
            new.into_iter()
                .filter(|f| p.dir.join("home").join(f).exists()),
        )
        .collect();
    assert!(changed.is_empty(), "changed for real: {changed:#?}");
}

/// Gimbal Manager's records can hold a password, and a waiting restore holds
/// the person's own files: hidden, not only kept.
#[test]
fn a_room_app_cant_read_gimbals_records_or_a_waiting_restore() {
    let Some(p) = Place::new("records") else {
        return;
    };
    p.rooms(ON);
    let files = [
        ".local/state/gimbal-manager/sunshine-password",
        ".local/share/gimbal-restore/staged/.ssh/id_ed25519",
    ];
    for f in files {
        write(p.dir.join("home").join(f), "SECRET");
    }
    let (code, out) = p.run("bad", "cat ~/.local/state/gimbal-manager/sunshine-password ~/.local/share/gimbal-restore/staged/.ssh/id_ed25519; echo done");
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("done") && !out.contains("SECRET"), "{out}");
    let log = p.log("bad");
    assert!(log.contains(".local/state/gimbal-manager"), "{log}");
    // Recording still blocks nothing.
    p.rooms(r#"{"schema":1,"default":"recording"}"#);
    let (_, out) = p.run("rec", "cat ~/.local/state/gimbal-manager/sunshine-password");
    assert!(out.contains("SECRET"), "{out}");
}

/// An app on the apt bridge (M30) works from its own folder in the cache:
/// it starts, answers, and puts its update there from inside its room. It
/// can't reach another app's, or make the next start write somewhere else.
#[test]
fn a_bridged_app_starts_and_updates_in_its_room() {
    let Some(p) = Place::new("bridge") else {
        return;
    };
    if !Path::new(env!("CARGO_BIN_EXE_gimbal-apt-bridge")).exists() {
        return;
    }
    p.rooms(ON);
    let index = p.dir.join("index.json");
    std::fs::write(
        &index,
        r#"{"version":1,"aptBridge":{"launcher":{"name":"Launcher","programs":["launcher"]}}}"#,
    )
    .unwrap();
    // The package's programs, as gimbal-nix lists them beside the bridged one.
    let package = p.dir.join("package/libexec/gimbal-apt-bridge");
    write(package.join("usr-bin/launcher"), "#!/bin/sh\necho v1\n");
    let start = package.join("launcher");
    write(start.clone(), "#!/bin/sh\nexec sh -c \"$1\"\n");
    std::fs::set_permissions(&start, std::fs::Permissions::from_mode(0o755)).unwrap();
    write(
        p.dir.join("home/.cache/gimbal-apt-bridge/other/bin/other"),
        "real",
    );
    let run = |script: &str| {
        let o = Command::new(env!("CARGO_BIN_EXE_gimbal-room"))
            .args(["run", "launcher", "--"])
            .arg(&start)
            .arg(script)
            .env("HOME", p.dir.join("home"))
            .env("XDG_RUNTIME_DIR", p.dir.join("run"))
            .env("GIMBAL_ROOMS_FILE", p.dir.join("rooms.json"))
            .env("GIMBAL_APT_BRIDGE_INDEX", &index)
            .env("GIMBAL_ROOM_QUIET", "1")
            .env_remove("GIMBAL_ROOM")
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("WAYLAND_SOCKET")
            .env_remove("XDG_CACHE_HOME")
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("XDG_DATA_HOME")
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
            .stdin(Stdio::null())
            .output()
            .unwrap();
        format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        )
    };
    // `install`'s last step: the new version's program beside the old one,
    // renamed over it, and where it came from.
    let out = run("/usr/bin/launcher; pkexec /bin/true; b=~/.cache/gimbal-apt-bridge
         printf '#!/bin/sh\\necho v2\\n' > $b/launcher/bin/.launcher.new && chmod 755 $b/launcher/bin/.launcher.new \
           && mv -f $b/launcher/bin/.launcher.new $b/launcher/bin/launcher && printf /new > $b/launcher/from/launcher
         /usr/bin/launcher
         (echo evil > $b/other/bin/other; mv $b/launcher/bin $b/launcher/bin2 && echo MOVED
          echo evil > $b/launcher/os-release) 2>/dev/null; echo done");
    assert!(
        out.contains("v1\n") && out.contains("v2\n") && out.contains("done"),
        "{out}"
    );
    assert!(!out.contains("MOVED"), "{out}");
    let b = ".cache/gimbal-apt-bridge";
    assert_eq!(p.home(&format!("{b}/other/bin/other")), "real");
    assert!(
        p.home(&format!("{b}/launcher/calls.log"))
            .contains("pkexec")
    );
    assert!(!p.home(&format!("{b}/launcher/os-release")).contains("evil"));

    // Links where the next start writes, outside the room: replaced, never
    // followed.
    let victims = ["a", "b", "c"].map(|n| format!(".local/bin/{n}"));
    for v in &victims {
        write(p.dir.join("home").join(v), "real");
    }
    let out = run(
        "cd ~/.cache/gimbal-apt-bridge/launcher; ln -sf ~/.local/bin/a bin/apt-get
         ln -sf ~/.local/bin/b bin/.launcher.new; ln -sf ~/.local/bin/c from/launcher; echo done",
    );
    assert!(out.contains("done"), "{out}");
    let out = run("/usr/bin/launcher; apt-get update; echo done");
    assert!(out.contains("v1\n") && out.contains("done"), "{out}");
    for v in &victims {
        assert_eq!(p.home(v), "real", "{v}");
    }
}
