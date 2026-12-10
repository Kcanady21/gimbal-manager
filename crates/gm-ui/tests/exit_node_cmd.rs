// SPDX-License-Identifier: GPL-3.0-or-later
//! `gimbal-manager --exit-node …` (M35 EN5), run as the bar's tile runs it:
//! no display, no session bus, stand-in `tailscale` and `ping` first on
//! `PATH`, a scratch cache. Each answer is JSON on one line.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use gm_core::exit_nodes::testing::{NETMAP, STATUS};

/// The stand-ins: `tailscale` answers `status --json` from
/// `status-<current ip>.json` (so `set` changes what it reports), `debug
/// netmap`, `debug prefs`, `exit-node suggest`, and records each call;
/// `ping` answers for 192.0.2.11 (Atlanta) only.
fn standins(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gm-exit-cmd-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("bin")).unwrap();
    let mut base: serde_json::Value = serde_json::from_str(STATUS).unwrap();
    let ips: Vec<String> = base["Peer"]
        .as_object()
        .unwrap()
        .values()
        .map(|p| p["TailscaleIPs"][0].as_str().unwrap().to_string())
        .collect();
    for current in ips.iter().map(String::as_str).chain([""]) {
        for p in base["Peer"].as_object_mut().unwrap().values_mut() {
            let mine = p["TailscaleIPs"][0] == current;
            p["ExitNode"] = mine.into();
        }
        std::fs::write(dir.join(format!("status-{current}.json")), base.to_string()).unwrap();
    }
    std::fs::write(dir.join("current"), "100.81.0.1").unwrap();
    std::fs::write(dir.join("netmap.json"), NETMAP).unwrap();
    let d = dir.display();
    let script = |name: &str, body: String| {
        let p = dir.join("bin").join(name);
        std::fs::write(&p, format!("#!/bin/sh\n{body}")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    script(
        "tailscale",
        format!(
            r#"echo "$*" >> {d}/calls
case "$1 $2" in
  "status --json") cat "{d}/status-$(cat {d}/current).json" ;;
  "debug netmap") cat {d}/netmap.json ;;
  "debug prefs") echo '{{"ExitNodeAllowLANAccess": true}}' ;;
  "exit-node suggest") exit 1 ;;
  "set --exit-node="*) printf '%s' "${{2#--exit-node=}}" > {d}/current ;;
esac
"#
        ),
    );
    script(
        "ping",
        format!(
            r#"eval "a=\${{$#}}"
echo "ping $a" >> {d}/calls
[ "$a" = 192.0.2.11 ] && {{ echo "rtt min/avg/max/mdev = 12.0/12.4/13.0/0.4 ms"; exit 0; }}
echo "100% packet loss"; exit 1
"#
        ),
    );
    dir
}

/// Runs the command with only the stand-ins and the system's basics on
/// `PATH`, no display and no session bus.
fn run(dir: &Path, args: &[&str]) -> (bool, String, String) {
    let path = format!(
        "{}:{}",
        dir.join("bin").display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let out = Command::new(env!("CARGO_BIN_EXE_gimbal-manager"))
        .arg("--exit-node")
        .args(args)
        .env_clear()
        .env("PATH", path)
        .env("HOME", dir)
        .env("XDG_CACHE_HOME", dir.join("cache"))
        .env("XDG_CONFIG_HOME", dir.join("config"))
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn json(text: &str) -> serde_json::Value {
    assert_eq!(text.lines().count(), 1, "one line: {text}");
    serde_json::from_str(text).unwrap()
}

#[test]
fn status_list_fastest_off_and_set() {
    let dir = standins("all");
    let (ok, out, err) = run(&dir, &["status"]);
    assert!(ok, "{err}");
    let v = json(&out);
    assert_eq!(v["running"], true);
    assert_eq!(v["current"]["city"], "Stockholm");
    assert_eq!(v["lan_access"], true);
    assert_eq!(v["words"], "Exit node: Stockholm, Sweden");

    let (ok, out, _) = run(&dir, &["list"]);
    assert!(ok);
    let v = json(&out);
    assert_eq!(v["own"][0]["name"], "home-server");
    assert_eq!(v["regions"][0]["name"], "North America");
    assert_eq!(v["regions"][0]["countries"][0]["code"], "US");
    assert_eq!(v["regions"][1]["countries"][0]["current"], true);

    let (ok, out, err) = run(&dir, &["fastest", "us"]);
    assert!(ok, "{err}");
    let v = json(&out);
    assert_eq!(v["current"]["city"], "Atlanta, GA");
    assert_eq!(v["current"]["ms"], 12.4);
    assert_eq!(v["words"], "Exit node: Atlanta, GA, USA · 12 ms");
    let calls = std::fs::read_to_string(dir.join("calls")).unwrap();
    assert!(calls.contains("ping 192.0.2.11\n"), "{calls}");
    assert!(calls.contains("set --exit-node=100.80.1.1\n"), "{calls}");
    assert!(
        !calls.contains("198.51.100"),
        "own device never pinged: {calls}"
    );
    // The time is remembered for the tile's next status.
    let (_, out, _) = run(&dir, &["status"]);
    assert_eq!(json(&out)["current"]["ms"], 12.4);
    assert!(dir.join("cache/gimbal-manager/exit-nodes.json").exists());

    // A state: Texas's servers don't answer; Tailscale's ranking there.
    let (ok, out, err) = run(&dir, &["fastest", "US-TX"]);
    assert!(ok, "{err}");
    let v = json(&out);
    assert_eq!(v["current"]["city"], "Dallas, TX");
    assert_eq!(v["current"]["fallback"], "ranking");
    assert_eq!(
        v["words"],
        "Exit node: Dallas, TX, USA (couldn't time the servers; used Tailscale's ranking)"
    );
    let (_, out, _) = run(&dir, &["list"]);
    let v = json(&out);
    let states = &v["regions"][0]["countries"][0]["states"];
    assert_eq!(states[3]["code"], "US-TX");
    assert_eq!(states[3]["current"], true);

    let (ok, out, _) = run(&dir, &["off"]);
    assert!(ok);
    let v = json(&out);
    assert!(v["current"].is_null());
    assert_eq!(v["words"], "Exit node: off");

    let (ok, out, _) = run(&dir, &["set", "100.64.0.2"]);
    assert!(ok);
    assert_eq!(json(&out)["words"], "Exit node: home-server");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn refusals_and_no_tailscale() {
    let dir = standins("refuse");
    let (ok, out, err) = run(&dir, &["fastest", "FR"]);
    assert!(!ok && out.is_empty());
    assert!(err.contains("no servers"), "{err}");
    let (ok, _, err) = run(&dir, &["fastest"]);
    assert!(
        !ok && err.starts_with("Use: gimbal-manager --exit-node"),
        "{err}"
    );
    let (ok, _, err) = run(&dir, &["nonsense"]);
    assert!(!ok && err.starts_with("Use:"), "{err}");
    // Not installed: not running, nothing to pick.
    std::fs::remove_file(dir.join("bin/tailscale")).unwrap();
    let empty = dir.join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_gimbal-manager"))
        .args(["--exit-node", "list"])
        .env_clear()
        .env("PATH", dir.join("bin"))
        .env("HOME", &dir)
        .env("XDG_CACHE_HOME", &empty)
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = json(&String::from_utf8_lossy(&out.stdout));
    assert_eq!(v["running"], false);
    assert_eq!(v["regions"].as_array().unwrap().len(), 0);
    let _ = std::fs::remove_dir_all(&dir);
}
