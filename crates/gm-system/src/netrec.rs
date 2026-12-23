// SPDX-License-Identifier: GPL-3.0-or-later
//! Records a sandbox run's connections (M50 Part A): the run gets a
//! network of its own from pasta, whose packet capture is read through a
//! named pipe as it's written (only each packet's start is kept, so a big
//! download never fills the disk), and strace's `connect` log says which
//! program made each connection. gm-core's `netrec` reads both.
//!
//! The run still has normal internet: this records, it doesn't block. Only
//! this computer's own services (`127.0.0.1`: Local AI, a dev server) are out
//! of its reach.
//!
//! Everything here is written from outside, to `Work::watched`, a folder the
//! sandbox never sees: in the shared `record` folder a script could swap a
//! file for a link and have Gimbal Manager write through it.

use gm_core::netrec::{Capture, Phase, Seen};
use gm_core::sandbox::Network;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The address the sandbox sends DNS to when the computer's own resolver
/// is on its loopback (127.0.0.53), which a network of its own can't
/// reach: pasta forwards it there.
pub const DNS_FORWARD: &str = "169.254.1.53";

fn phase_name(phase: Phase) -> &'static str {
    match phase {
        Phase::Install => "install",
        Phase::Trial => "trial",
    }
}

/// The capture's summary for a phase, in the run's `watched` folder.
pub fn seen_path(watched: &Path, phase: Phase) -> PathBuf {
    watched.join(format!("net-{}.json", phase_name(phase)))
}

/// strace's log for a phase.
pub fn strace_path(watched: &Path, phase: Phase) -> PathBuf {
    watched.join(format!("connect-{}.txt", phase_name(phase)))
}

/// Whether the phase's connections were recorded, as the run left it.
pub fn status_path(watched: &Path, phase: Phase) -> PathBuf {
    watched.join(format!("net-{}-status", phase_name(phase)))
}

/// One phase's recording, started before its run.
pub struct Recorder {
    fifo: PathBuf,
    watched: PathBuf,
    phase: Phase,
    done: async_channel::Receiver<Seen>,
    /// What goes in front of bubblewrap's arguments.
    pub prefix: Vec<String>,
    /// The resolver the sandbox must use instead of the system's (its own
    /// `/etc/resolv.conf`), when the system's is on loopback.
    pub dns: Option<String>,
}

/// The computer's nameservers, in order.
fn resolvers() -> Vec<String> {
    fs::read_to_string("/etc/resolv.conf")
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.trim().strip_prefix("nameserver"))
        .map(|a| a.trim().to_string())
        .collect()
}

/// The computer's first nameserver is on loopback (systemd-resolved).
fn loopback_resolver() -> bool {
    resolvers()
        .first()
        .and_then(|a| a.parse::<std::net::IpAddr>().ok())
        .is_some_and(|a| a.is_loopback())
}

/// Sets up the recording, or says why it can't be (pasta missing).
pub fn start(watched: &Path, phase: Phase) -> Result<Recorder, String> {
    // passt and pasta are one program that picks its mode by the name it's
    // started as: `system_program` follows the link to passt, so start it
    // through the `pasta` link beside it.
    let pasta = crate::sandbox::system_program("pasta")
        .map(|p| {
            let link = p.with_file_name("pasta");
            if link.exists() { link } else { p }
        })
        .filter(|p| p.file_name().is_some_and(|n| n == "pasta"))
        .ok_or_else(|| {
            "pasta isn't installed, so Gimbal couldn't record its connections.".to_string()
        })?;
    let fifo = watched.join(format!("net-{}.fifo", phase_name(phase)));
    let _ = fs::remove_file(&fifo);
    rustix::fs::mknodat(
        rustix::fs::CWD,
        &fifo,
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
        0,
    )
    .map_err(|e| format!("Gimbal couldn't record its connections: {e}"))?;
    let (tx, rx) = async_channel::bounded(1);
    let reader = fifo.clone();
    std::thread::spawn(move || {
        let mut capture = Capture::new();
        // Blocks until pasta opens it (or `finish` does, to end it).
        if let Ok(mut f) = fs::File::open(&reader) {
            let mut buf = vec![0u8; 64 * 1024];
            loop {
                match f.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => capture.feed(&buf[..n]),
                }
            }
        }
        let _ = tx.send_blocking(capture.finish());
    });
    let dns = loopback_resolver().then(|| DNS_FORWARD.to_string());
    let mut prefix: Vec<String> = vec![
        pasta.display().to_string(),
        "--config-net".into(),
        "--quiet".into(),
        "--pcap".into(),
        fifo.display().to_string(),
        // Without it, the router's address inside leads to this computer's
        // own loopback, with every service that only listens there.
        "--no-map-gw".into(),
        // Nothing from outside may connect in.
        "-t".into(),
        "none".into(),
        "-u".into(),
        "none".into(),
        "-T".into(),
        "none".into(),
        "-U".into(),
        "none".into(),
    ];
    if let Some(d) = &dns {
        prefix.extend(["--dns-forward".into(), d.clone()]);
    }
    prefix.push("--".into());
    if let Some(strace) = crate::sandbox::system_program("strace") {
        prefix.extend([
            strace.display().to_string(),
            "-f".into(),
            "-qq".into(),
            "-Y".into(),
            "-e".into(),
            "signal=none".into(),
        ]);
        let log = strace_path(watched, phase).display().to_string();
        // The trial also watches for the app opening the places malware is
        // after (B5). Every file a program opens would fill the log, so
        // only the lines that name one are kept. Not during the install:
        // a build opens files by the million.
        match (phase, crate::sandbox::system_program("grep")) {
            (Phase::Trial, Some(grep)) => prefix.extend([
                "--seccomp-bpf".into(),
                "-e".into(),
                "trace=connect,%file".into(),
                "-o".into(),
                format!(
                    "|{} >{}",
                    gm_core::sandbox::shell_words(&[
                        grep.display().to_string(),
                        "--line-buffered".into(),
                        "-aE".into(),
                        format!(" connect\\(|{}", gm_core::protected::grep_pattern()),
                    ]),
                    gm_core::sandbox::shell_words(&[log]),
                ),
            ]),
            _ => prefix.extend(["-e".into(), "trace=connect".into(), "-o".into(), log]),
        }
    }
    Ok(Recorder {
        fifo,
        watched: watched.to_path_buf(),
        phase,
        done: rx,
        prefix,
        dns,
    })
}

impl Recorder {
    /// After the run: ends the reading (if pasta never opened the pipe,
    /// opening it for writing here lets the reader go), saves the summary
    /// and says whether it's whole.
    pub async fn finish(self) -> Network {
        if let Ok(fd) = rustix::fs::open(
            &self.fifo,
            rustix::fs::OFlags::WRONLY | rustix::fs::OFlags::NONBLOCK,
            rustix::fs::Mode::empty(),
        ) {
            drop(fd);
        }
        let mut seen = None;
        for _ in 0..50 {
            if let Ok(s) = self.done.try_recv() {
                seen = Some(s);
                break;
            }
            glib::timeout_future(Duration::from_millis(100)).await;
        }
        let _ = fs::remove_file(&self.fifo);
        let network = match seen {
            Some(s) => {
                let whole = s.broken_after.is_none();
                let _ = fs::write(
                    seen_path(&self.watched, self.phase),
                    serde_json::to_string(&s).unwrap_or_default(),
                );
                if whole {
                    Network::Recorded
                } else {
                    Network::NotRecorded(
                        "Part of its connections couldn't be read, so the list may be missing some.".into(),
                    )
                }
            }
            None => Network::NotRecorded("Gimbal couldn't read its connections.".into()),
        };
        save_status(&self.watched, self.phase, &network);
        network
    }
}

pub fn save_status(watched: &Path, phase: Phase, network: &Network) {
    let text = match network {
        Network::Recorded => "recorded".to_string(),
        Network::NotRecorded(why) => format!("not\n{why}"),
        Network::Unknown => String::new(),
    };
    let _ = fs::write(status_path(watched, phase), text);
}

/// What a phase recorded: its status and connections.
pub fn load(watched: &Path, phase: Phase) -> (Network, Vec<gm_core::netrec::Connection>) {
    let status = fs::read_to_string(status_path(watched, phase)).unwrap_or_default();
    let network = if status.trim() == "recorded" {
        Network::Recorded
    } else if let Some(why) = status.strip_prefix("not\n") {
        Network::NotRecorded(why.trim().to_string())
    } else {
        Network::Unknown
    };
    let seen: Seen = fs::read_to_string(seen_path(watched, phase))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    let strace = fs::read_to_string(strace_path(watched, phase)).unwrap_or_default();
    let mut dns = resolvers();
    dns.push(DNS_FORWARD.to_string());
    (
        network,
        gm_core::netrec::connections(&seen, &strace, phase, &dns),
    )
}

/// Ends a process and everything under it (pasta's, strace's and
/// bubblewrap's children don't all go with their parent).
pub fn kill_tree(pid: i32) {
    for _ in 0..2 {
        for p in crate::sandbox::descendants(pid).into_iter().rev() {
            if let Some(p) = rustix::process::Pid::from_raw(p) {
                let _ = rustix::process::kill_process(p, rustix::process::Signal::KILL);
            }
        }
    }
}
