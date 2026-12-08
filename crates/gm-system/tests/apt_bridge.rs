// SPDX-License-Identifier: GPL-3.0-or-later
//! `gimbal-apt-bridge`'s stand-ins, run as the view runs them (M30). The
//! view itself is checked only on NixOS, where `/usr/bin` holds nothing
//! else: elsewhere `/bin` is `/usr/bin` and a fresh one would hide `sh`.

use std::path::{Path, PathBuf};
use std::process::Command;

fn fixture(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gm-apt-bridge-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("apps.json"),
        r#"{"version":1,"debs":[
          {"id":"photocraft","version":"0.24.3-1","maintainer":"","summary":"","file":"f","sha256":"","size":1,"updatedBy":"artcraft-launcher"},
          {"id":"zoom","version":"7.2-1","maintainer":"","summary":"","file":"z","sha256":"","size":1}]}"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("index.json"),
        r#"{"version":1,"aptBridge":{"artcraft-launcher":{"name":"ArtCraft Launcher"}}}"#,
    )
    .unwrap();
    dir
}

fn bridge(dir: &Path, args: &[&str]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_gimbal-apt-bridge"))
        .args(args)
        .env("GIMBAL_APT_BRIDGE_APPS", dir.join("apps.json"))
        .env("GIMBAL_APT_BRIDGE_INDEX", dir.join("index.json"))
        .env("GIMBAL_APT_BRIDGE", "artcraft-launcher")
        .output()
        .unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn dpkg_query_answers_like_dpkg() {
    let d = fixture("query");
    let (c, out, _) = bridge(
        &d,
        &[
            "stand-in",
            "dpkg-query",
            "-W",
            "-f",
            "${Package}|${db:Status-Status}|${Version}\\n",
        ],
    );
    assert_eq!(
        (c, out.as_str()),
        (0, "photocraft|installed|0.24.3-1\nzoom|installed|7.2-1\n")
    );
    let (c, out, err) = bridge(
        &d,
        &[
            "stand-in",
            "dpkg-query",
            "-W",
            "-f",
            "${Version}\\n",
            "nope",
        ],
    );
    assert_eq!((c, out.as_str()), (1, ""));
    assert!(err.contains("no packages found matching nope"));
    let (c, _, err) = bridge(&d, &["stand-in", "dpkg-query", "-S", "/usr/bin/photocraft"]);
    assert_eq!(c, 1);
    assert!(err.contains("no path found matching pattern /usr/bin/photocraft"));
    // Through pkexec, as the launcher calls apt and dpkg.
    let (c, out, _) = bridge(
        &d,
        &[
            "stand-in",
            "pkexec",
            "/usr/bin/dpkg-query",
            "-W",
            "-f",
            "${Package}\\n",
            "zoom",
        ],
    );
    assert_eq!((c, out.as_str()), (0, "zoom\n"));
}

#[test]
fn what_it_doesnt_know_is_refused() {
    let d = fixture("refuse");
    assert_eq!(bridge(&d, &["stand-in", "apt-get", "update"]).0, 100);
    assert_eq!(
        bridge(&d, &["stand-in", "apt-get", "install", "-y", "photocraft"]).0,
        100
    );
    assert_eq!(
        bridge(&d, &["stand-in", "pkexec", "/bin/bash", "-c", "id"]).0,
        127
    );
    assert_eq!(
        bridge(&d, &["stand-in", "pkexec", "/usr/bin/pkexec", "x"]).0,
        127
    );
    // Only its own packages are removed: Zoom was installed by Gimbal.
    let (c, _, err) = bridge(&d, &["stand-in", "dpkg", "-r", "zoom"]);
    assert_eq!(c, 100);
    assert!(
        err.contains("remove it in Gimbal Manager's Library"),
        "{err}"
    );
    // An app that isn't on the list can't start a view.
    assert_eq!(bridge(&d, &["run", "some-app", "--", "true"]).0, 2);
}

#[test]
fn the_view_shows_ubuntu_and_the_stand_ins() {
    if !std::path::Path::new("/run/current-system").exists() {
        eprintln!("skipped: the view is checked on NixOS (the build VM)");
        return;
    }
    let d = fixture("view");
    let (c, out, err) = bridge(
        &d,
        &[
            "run",
            "artcraft-launcher",
            "--",
            "sh",
            "-c",
            "grep ^ID= /etc/os-release; ls /usr/bin; command -v dpkg-query",
        ],
    );
    assert_eq!(c, 0, "{err}");
    assert!(out.contains("ID=ubuntu"), "{out}");
    for n in ["apt-get", "dpkg", "dpkg-query", "pkexec"] {
        assert!(out.contains(n), "{out}");
    }
    assert!(out.contains("/usr/bin/dpkg-query"), "{out}");
}
