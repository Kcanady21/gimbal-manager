// SPDX-License-Identifier: GPL-3.0-or-later
//! The fastest Mullvad server in a country, and Gimbal's exit-node tile on
//! Noctalia's bar (gimbal-manager-prompts/M35-exit-node-picker.md, EN2, EN4,
//! EN5). gm-core decides; this runs the programs.
//!
//! Blocking on purpose: `gimbal-manager --exit-node …` (the bar's tile) runs
//! it with no main loop, and the window runs it with `gio::spawn_blocking`.
//! The programs are named in `Tools`, so the tests can stand in for them.
//!
//! Every program runs as the user: `tailscale` as its operator (Gimbal's
//! recipe), `ping` through NixOS's capability wrapper, `noctalia msg` against
//! the person's own Noctalia. Never location services (geoclue).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use gm_core::exit_nodes::{self as en, Cache, Cached, Pick};
use gm_core::tailscale::{ExitNode, Status};

/// The programs run, by name on `PATH` unless a test says otherwise.
#[derive(Debug, Clone)]
pub struct Tools {
    pub tailscale: String,
    pub ping: String,
    pub noctalia: String,
}

impl Default for Tools {
    fn default() -> Tools {
        Tools {
            tailscale: "tailscale".into(),
            ping: "ping".into(),
            noctalia: "noctalia".into(),
        }
    }
}

/// How many pings run at once.
const AT_ONCE: usize = 12;

/// Runs `program args`: (succeeded, standard output, standard error).
/// `None` when the program isn't there.
fn run(program: &str, args: &[&str]) -> Option<(bool, String, String)> {
    let mut tries = 0;
    let out = loop {
        match Command::new(program).args(args).output() {
            Ok(out) => break out,
            // "Text file busy": a program written a moment ago is still
            // open in a process another thread is starting (the tests'
            // stand-ins). It passes within milliseconds.
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy && tries < 20 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            Err(_) => return None,
        }
    };
    Some((
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    ))
}

/// Tailscale's status; `None` when it isn't installed or its service isn't
/// running.
pub fn status(t: &Tools) -> Option<Status> {
    let (_, out, _) = run(&t.tailscale, &["status", "--json"])?;
    Status::parse(&out).ok()
}

/// Whether the local network stays reachable with an exit node.
pub fn lan_access(t: &Tools) -> Option<bool> {
    let (ok, out, _) = run(&t.tailscale, &["debug", "prefs"])?;
    ok.then(|| gm_core::tailscale::lan_from_prefs(&out))
        .flatten()
}

/// `tailscale set --exit-node=<ip>` (`None`: off).
pub fn set(t: &Tools, ip: Option<&str>) -> Result<(), String> {
    let arg = format!("--exit-node={}", ip.unwrap_or(""));
    match run(&t.tailscale, &["set", &arg]) {
        None => Err("Tailscale isn't installed.".into()),
        Some((true, ..)) => Ok(()),
        Some((false, out, err)) => Err(gm_core::tailscale::error_words(&format!("{err}\n{out}"))),
    }
}

/// The public addresses of Mullvad's servers (Tailscale IP → address).
fn endpoints(t: &Tools) -> HashMap<String, String> {
    run(&t.tailscale, &["debug", "netmap"])
        .filter(|(ok, ..)| *ok)
        .and_then(|(_, out, _)| en::endpoints(&out).ok())
        .unwrap_or_default()
}

/// One server's average time in ms, `None` when it didn't answer.
fn ping(t: &Tools, addr: &str) -> Option<f64> {
    let args = en::ping_args(addr);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let (_, out, _) = run(&t.ping, &args)?;
    en::ping_average(&out)
}

/// Times each candidate at its public address, `AT_ONCE` at a time.
/// Tailscale IP → ms. When an exit node is already on, the pings go through
/// it, so each time includes that extra step; the order stays fair.
pub fn time_servers(
    t: &Tools,
    candidates: &[ExitNode],
    endpoints: &HashMap<String, String>,
) -> HashMap<String, f64> {
    let targets: Vec<(String, String)> = candidates
        .iter()
        .filter_map(|n| endpoints.get(&n.ip).map(|a| (n.ip.clone(), a.clone())))
        .collect();
    let mut times = HashMap::new();
    for chunk in targets.chunks(AT_ONCE) {
        std::thread::scope(|s| {
            let handles: Vec<_> = chunk
                .iter()
                .map(|(ip, addr)| s.spawn(move || (ip.clone(), ping(t, addr))))
                .collect();
            for h in handles {
                if let Ok((ip, Some(ms))) = h.join() {
                    times.insert(ip, ms);
                }
            }
        });
    }
    times
}

/// Where the person roughly is: the place of the server Tailscale
/// suggests. Held for this pick only.
fn suggested_place(t: &Tools, s: &Status) -> Option<(f64, f64)> {
    let (_, out, _) = run(&t.tailscale, &["exit-node", "suggest"])?;
    en::place_of(s, &en::suggested(&out)?)
}

pub fn cache_path() -> PathBuf {
    glib::user_cache_dir()
        .join("gimbal-manager")
        .join("exit-nodes.json")
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn read_cache(path: &Path) -> Cache {
    std::fs::read_to_string(path)
        .map(|t| en::read_cache(&t))
        .unwrap_or_default()
}

fn write_cache(path: &Path, cache: &Cache) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(text) = serde_json::to_string(cache) {
        let _ = std::fs::write(path, text);
    }
}

/// The time a fresh cached pick has for the exit node in use.
pub fn cached_ms(path: &Path, ip: &str) -> Option<f64> {
    en::cached_ms(&read_cache(path), ip, now())
}

/// EN2: which server to use in the country `code`, without setting it.
pub fn choose(t: &Tools, cache: &Path, code: &str) -> Result<Pick, String> {
    let s = status(t).ok_or("Tailscale isn't running.")?;
    let country = en::country(&s, code)
        .ok_or_else(|| format!("Mullvad has no servers in “{code}” on this tailnet."))?;
    if let Some(p) = en::from_cache(&read_cache(cache), &country, now()) {
        return Ok(p);
    }
    let candidates = en::candidates(&country);
    let times = time_servers(t, &candidates, &endpoints(t));
    // Only when nothing answered: ask Tailscale where it thinks we are.
    let from = if times.is_empty() {
        suggested_place(t, &s)
    } else {
        None
    };
    en::decide(&country, &candidates, &times, from)
        .ok_or_else(|| format!("No server in {} is online.", country.name))
}

/// EN2: the fastest server in `code`, set as the exit node and kept for
/// `CACHE_SECS` (the server only, never where the person is).
pub fn fastest(t: &Tools, cache: &Path, code: &str) -> Result<Pick, String> {
    let p = choose(t, cache, code)?;
    set(t, Some(&p.node.ip))?;
    let mut c = read_cache(cache);
    c.insert(
        code.to_ascii_uppercase(),
        Cached {
            ip: p.node.ip.clone(),
            ms: p.ms,
            fallback: p.fallback,
            at: now(),
        },
    );
    write_cache(cache, &c);
    Ok(p)
}

// EN4: Gimbal's tile on Noctalia's bar, through Noctalia's own commands
// only (D17 note, Dec 10): never Noctalia's files, never other settings.

fn msg(t: &Tools, args: &[&str]) -> Result<String, String> {
    let mut all = vec!["msg"];
    all.extend_from_slice(args);
    match run(&t.noctalia, &all) {
        None => Err("Noctalia isn't installed.".into()),
        Some((true, out, _)) => Ok(out),
        Some((false, out, err)) => {
            let first = format!("{err}\n{out}")
                .lines()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("")
                .trim()
                .to_string();
            Err(first)
        }
    }
}

/// Each lane of the main bar Noctalia has (a lane it doesn't have is left
/// out).
fn lanes(t: &Tools) -> Vec<(&'static str, Vec<String>)> {
    en::LANES
        .iter()
        .filter_map(|l| {
            let out = msg(t, &["config-get", l]).ok()?;
            Some((*l, en::parse_list(&out)?))
        })
        .collect()
}

/// Whether the tile is on the bar; `None` when Noctalia isn't running.
pub fn on_bar(t: &Tools) -> Option<bool> {
    let enabled = msg(t, &["config-get", "plugins.enabled"]).ok()?;
    let enabled = en::parse_list(&enabled).unwrap_or_default();
    Some(
        enabled.iter().any(|p| p == en::PLUGIN_ID)
            && lanes(t)
                .iter()
                .any(|(_, l)| l.iter().any(|w| w == en::BAR_WIDGET)),
    )
}

/// Puts the tile on the bar (after "network") or takes it off.
pub fn set_on_bar(t: &Tools, on: bool) -> Result<(), String> {
    let refused = |e: String| {
        format!("The top bar didn't take the change. {e}")
            .trim()
            .to_string()
    };
    if on {
        msg(t, &["plugins", "enable", en::PLUGIN_ID]).map_err(refused)?;
        let all = lanes(t);
        if all
            .iter()
            .any(|(_, l)| l.iter().any(|w| w == en::BAR_WIDGET))
        {
            return Ok(());
        }
        let end = all
            .iter()
            .find(|(n, _)| *n == "bar.main.end")
            .map(|(_, l)| l.clone())
            .unwrap_or_default();
        msg(
            t,
            &[
                "config-set",
                "bar.main.end",
                &en::list_text(&en::lane_with(&end)),
            ],
        )
        .map_err(refused)?;
    } else {
        for (name, lane) in lanes(t) {
            if lane.iter().any(|w| w == en::BAR_WIDGET) {
                msg(
                    t,
                    &["config-set", name, &en::list_text(&en::lane_without(&lane))],
                )
                .map_err(refused)?;
            }
        }
        msg(t, &["plugins", "disable", en::PLUGIN_ID]).map_err(refused)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// A scratch folder with stand-ins: `tailscale` answers from files and
    /// records `set`; `ping` answers from `times` (address → ms) and records
    /// each address; `noctalia` keeps its lists in files and records each
    /// call.
    fn standins(name: &str, times: &[(&str, &str)]) -> (PathBuf, Tools) {
        let dir = std::env::temp_dir().join(format!("gm-exit-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("status.json"), en::testing::STATUS).unwrap();
        std::fs::write(dir.join("netmap.json"), en::testing::NETMAP).unwrap();
        let d = dir.display();
        let script = |file: &str, body: String| {
            let p = dir.join(file);
            std::fs::write(&p, format!("#!/bin/sh\n{body}")).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
            p.display().to_string()
        };
        let tailscale = script(
            "tailscale",
            format!(
                r#"echo "$*" >> {d}/calls
case "$1 $2" in
  "status --json") cat {d}/status.json ;;
  "debug netmap") [ -f {d}/no-netmap ] && exit 1; cat {d}/netmap.json ;;
  "exit-node suggest") [ -f {d}/suggest ] && cat {d}/suggest || exit 1 ;;
  "set "*) if [ -f {d}/set-fails ]; then echo "Access denied" >&2; exit 1; fi ;;
esac
"#
            ),
        );
        let mut cases = String::new();
        for (addr, ms) in times {
            cases.push_str(&format!(
                "  {addr}) echo \"rtt min/avg/max/mdev = {ms}/{ms}/{ms}/0.1 ms\" ;;\n"
            ));
        }
        let last = "eval \"a=\\${$#}\"";
        let ping = script(
            "ping",
            format!(
                "{last}\necho \"ping $a\" >> {d}/calls\ncase \"$a\" in\n{cases}  *) echo \"100% packet loss\"; exit 1 ;;\nesac\n"
            ),
        );
        std::fs::write(dir.join("plugins.enabled"), "[ 'kyle/gimbal-layouts' ]").unwrap();
        std::fs::write(dir.join("bar.main.end"), "[ 'tray', 'network', 'volume' ]").unwrap();
        let noctalia = script(
            "noctalia",
            format!(
                r#"shift
echo "noctalia $*" >> {d}/calls
[ -f {d}/noctalia-off ] && {{ echo "error: no running instance" >&2; exit 1; }}
case "$1" in
  config-get) [ -f "{d}/$2" ] && cat "{d}/$2" || {{ echo "error: path not found: $2" >&2; exit 1; }} ;;
  config-set) echo "$3" > "{d}/$2"; echo ok ;;
  plugins) echo ok ;;
esac
"#
            ),
        );
        (
            dir,
            Tools {
                tailscale,
                ping,
                noctalia,
            },
        )
    }

    fn calls(dir: &Path) -> String {
        std::fs::read_to_string(dir.join("calls")).unwrap_or_default()
    }

    #[test]
    fn the_fastest_is_set_and_kept() {
        let (dir, t) = standins(
            "fast",
            &[
                ("192.0.2.1", "30.2"),
                ("192.0.2.11", "12.4"),
                ("192.0.2.21", "40.0"),
            ],
        );
        let cache = dir.join("cache/exit-nodes.json");
        let p = fastest(&t, &cache, "us").unwrap();
        assert_eq!(p.node.name, "us-atl-wg-001");
        assert_eq!((p.ms, p.fallback), (Some(12.4), None));
        let c = calls(&dir);
        // Each candidate's public address, the person's own device never.
        for a in ["192.0.2.1", "192.0.2.11", "192.0.2.21", "192.0.2.2"] {
            assert!(c.contains(&format!("ping {a}\n")), "{c}");
        }
        assert!(!c.contains("198.51.100") && !c.contains("192.168"), "{c}");
        assert!(!c.contains("exit-node suggest"), "timed: no need to ask");
        assert!(c.ends_with("set --exit-node=100.80.1.1\n"), "{c}");
        // Kept: the same country again doesn't ping.
        std::fs::remove_file(dir.join("calls")).unwrap();
        let p = fastest(&t, &cache, "US").unwrap();
        assert_eq!(p.node.ip, "100.80.1.1");
        assert_eq!(calls(&dir).matches("ping ").count(), 0);
        assert_eq!(cached_ms(&cache, "100.80.1.1"), Some(12.4));
        // A state: only its own servers are timed.
        std::fs::remove_file(dir.join("calls")).unwrap();
        let p = fastest(&t, &cache, "US-FL").unwrap();
        assert_eq!((p.node.name.as_str(), p.ms), ("us-mia-wg-001", Some(30.2)));
        let c = calls(&dir);
        assert_eq!(c.matches("ping ").count(), 2, "{c}");
        assert!(
            c.contains("ping 192.0.2.1\n") && c.contains("ping 192.0.2.2\n"),
            "{c}"
        );
        assert!(
            fastest(&t, &cache, "US-WY")
                .unwrap_err()
                .contains("no servers")
        );
        let text = std::fs::read_to_string(&cache).unwrap();
        assert!(!text.contains("lat") && !text.contains("25.7"), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn nothing_answers_then_the_nearest_city() {
        let (dir, t) = standins("near", &[]);
        std::fs::write(
            dir.join("suggest"),
            "Suggested exit node: us-mia-wg-002.mullvad.ts.net.\n",
        )
        .unwrap();
        let cache = dir.join("exit-nodes.json");
        let p = fastest(&t, &cache, "US").unwrap();
        assert_eq!(p.node.name, "us-mia-wg-001", "Miami, not Chicago");
        assert_eq!(p.fallback, Some(en::Fallback::Nearest));
        // A fallback isn't kept: next time it tries again.
        std::fs::remove_file(dir.join("calls")).unwrap();
        std::fs::remove_file(dir.join("suggest")).unwrap();
        let p = fastest(&t, &cache, "US").unwrap();
        assert!(calls(&dir).contains("ping "));
        assert_eq!(p.node.name, "us-chi-wg-301");
        assert_eq!(p.fallback, Some(en::Fallback::Ranking));
        // No netmap: no pings at all, still a pick.
        std::fs::write(dir.join("no-netmap"), "").unwrap();
        std::fs::remove_file(dir.join("calls")).unwrap();
        let p = fastest(&t, &cache, "US").unwrap();
        assert!(!calls(&dir).contains("ping "));
        assert_eq!(p.fallback, Some(en::Fallback::Ranking));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn refusals_in_words() {
        let (dir, t) = standins("refuse", &[("192.0.2.31", "50")]);
        let cache = dir.join("exit-nodes.json");
        assert!(
            fastest(&t, &cache, "FR")
                .unwrap_err()
                .contains("no servers")
        );
        std::fs::write(dir.join("set-fails"), "").unwrap();
        assert!(fastest(&t, &cache, "SE").unwrap_err().contains("operator"));
        assert!(!cache.exists(), "nothing kept when the set failed");
        let gone = Tools {
            tailscale: dir.join("missing").display().to_string(),
            ..t.clone()
        };
        assert!(
            fastest(&gone, &cache, "SE")
                .unwrap_err()
                .contains("isn't running")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_tile_goes_on_and_off_the_bar() {
        let (dir, t) = standins("bar", &[]);
        assert_eq!(on_bar(&t), Some(false));
        set_on_bar(&t, true).unwrap();
        let c = calls(&dir);
        assert!(
            c.contains("noctalia plugins enable kyle/gimbal-exit-node\n"),
            "{c}"
        );
        assert!(
            c.contains(
                "noctalia config-set bar.main.end ['tray', 'network', 'exit-node', 'volume']\n"
            ),
            "{c}"
        );
        std::fs::write(
            dir.join("plugins.enabled"),
            "[ 'kyle/gimbal-layouts', 'kyle/gimbal-exit-node' ]",
        )
        .unwrap();
        assert_eq!(on_bar(&t), Some(true));
        // Already there: no second copy.
        std::fs::remove_file(dir.join("calls")).unwrap();
        set_on_bar(&t, true).unwrap();
        assert!(!calls(&dir).contains("config-set"));
        // Off: out of every lane that has it, then disabled.
        std::fs::write(dir.join("bar.main.start"), "[ 'exit-node', 'launcher' ]").unwrap();
        set_on_bar(&t, false).unwrap();
        let c = calls(&dir);
        assert!(
            c.contains("config-set bar.main.start ['launcher']\n"),
            "{c}"
        );
        assert!(
            c.contains("config-set bar.main.end ['tray', 'network', 'volume']\n"),
            "{c}"
        );
        assert!(
            c.ends_with("noctalia plugins disable kyle/gimbal-exit-node\n"),
            "{c}"
        );
        // Noctalia not running: unknown, and a refusal in words.
        std::fs::write(dir.join("noctalia-off"), "").unwrap();
        assert_eq!(on_bar(&t), None);
        let e = set_on_bar(&t, true).unwrap_err();
        assert!(e.starts_with("The top bar didn't take the change."), "{e}");
        assert!(e.contains("no running instance"), "{e}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
