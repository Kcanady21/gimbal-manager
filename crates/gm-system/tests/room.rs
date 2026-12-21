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
        for f in ["mango-1.sock", "keyring", "pulse", "wayland-0"] {
            std::fs::write(r.join(f), f).unwrap();
        }
        Some(Place { dir, bus: None })
    }

    fn rooms(&self, json: &str) {
        std::fs::write(self.dir.join("rooms.json"), json).unwrap();
    }

    fn run(&self, app: &str, script: &str) -> (i32, String) {
        let me = env!("CARGO_BIN_EXE_gimbal-room");
        let mut c = Command::new(me);
        c.args(["run", app, "--", "sh", "-c", script])
            .env("HOME", self.dir.join("home"))
            .env("XDG_RUNTIME_DIR", self.dir.join("run"))
            .env("GIMBAL_ROOMS_FILE", self.dir.join("rooms.json"))
            .env("GIMBAL_ROOM_QUIET", "1")
            .env("SSH_AUTH_SOCK", self.dir.join("run/keyring"))
            .env_remove("GIMBAL_ROOM")
            .env_remove("XDG_DATA_HOME")
            .env_remove("XDG_CONFIG_HOME")
            .current_dir(self.dir.join("home/Documents"))
            .stdin(Stdio::null());
        match &self.bus {
            Some(_) => c.env(
                "DBUS_SESSION_BUS_ADDRESS",
                format!("unix:path={}", self.dir.join("run/bus").display()),
            ),
            None => c.env_remove("DBUS_SESSION_BUS_ADDRESS"),
        };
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
    assert!(out.contains("pulse") && out.contains("wayland-0"), "{out}");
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
    let sock = p.dir.join("run/bus");
    p.bus = Some(
        Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--nopidfile"])
            .arg(format!("--address=unix:path={}", sock.display()))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    for _ in 0..50 {
        if Path::new(&sock).exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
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
