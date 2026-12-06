// SPDX-License-Identifier: GPL-3.0-or-later
//! Running helper programs (dpkg-deb, sha256sum, nix-store, nixos-rebuild)
//! without blocking the main loop.

use std::ffi::OsStr;

use gio::prelude::*;

/// A finished program: whether it exited 0, and what it printed.
pub struct Output {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
    /// The exit status, when it exited (not killed).
    pub code: Option<i32>,
}

fn spawn(argv: &[&str], flags: gio::SubprocessFlags) -> Result<gio::Subprocess, String> {
    let args: Vec<&OsStr> = argv.iter().map(OsStr::new).collect();
    gio::Subprocess::newv(&args, flags).map_err(|e| format!("couldn't start {}: {e}", argv[0]))
}

/// Runs to the end and collects the output.
pub async fn output(argv: &[&str]) -> Result<Output, String> {
    run_with(argv, None).await
}

/// `output`, with `input` on standard input (a drive's password, M3 DR9:
/// never on the command line).
pub async fn with_input(argv: &[&str], input: &str) -> Result<Output, String> {
    run_with(argv, Some(input)).await
}

async fn run_with(argv: &[&str], input: Option<&str>) -> Result<Output, String> {
    let mut flags = gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_PIPE;
    if input.is_some() {
        flags |= gio::SubprocessFlags::STDIN_PIPE;
    }
    let child = spawn(argv, flags)?;
    let (stdout, stderr) = child
        .communicate_utf8_future(input.map(str::to_string))
        .await
        .map_err(|e| format!("{}: {e}", argv[0]))?;
    Ok(Output {
        code: child.has_exited().then(|| child.exit_status()),
        ok: child.is_successful(),
        stdout: stdout.map(|s| s.to_string()).unwrap_or_default(),
        stderr: stderr.map(|s| s.to_string()).unwrap_or_default(),
    })
}

/// Like `output`, but an error unless it exited 0; the error carries the
/// last line it printed.
pub async fn checked(argv: &[&str]) -> Result<String, String> {
    let out = output(argv).await?;
    if out.ok {
        Ok(out.stdout)
    } else {
        let last = out
            .stderr
            .lines()
            .chain(out.stdout.lines())
            .rfind(|l| !l.trim().is_empty())
            .unwrap_or("no output")
            .to_string();
        Err(format!("{} failed: {last}", argv[0]))
    }
}

/// Runs a long program (the rebuild), handing every output line to `line`
/// as it comes. Returns whether it exited 0.
pub async fn streamed(argv: &[&str], mut line: impl FnMut(&str)) -> Result<bool, String> {
    let child = spawn(
        argv,
        gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_MERGE,
    )?;
    let stdout = child
        .stdout_pipe()
        .ok_or_else(|| format!("{}: no output pipe", argv[0]))?;
    let lines = gio::DataInputStream::new(&stdout);
    loop {
        match lines.read_line_future(glib::Priority::DEFAULT).await {
            Ok(Some(bytes)) => line(String::from_utf8_lossy(&bytes).trim_end()),
            Ok(None) => break,
            Err(e) => {
                line(&format!("(reading the output failed: {e})"));
                break;
            }
        }
    }
    child
        .wait_future()
        .await
        .map_err(|e| format!("{}: {e}", argv[0]))?;
    Ok(child.is_successful())
}

/// `streamed`, stopped when `cancel` is cancelled (P5e: a prepare steps
/// aside for the user). Returns whether it exited 0; a cancelled run is an
/// error.
pub async fn streamed_cancellable(
    argv: &[&str],
    line: impl FnMut(&str),
    cancel: &gio::Cancellable,
) -> Result<bool, String> {
    let child = spawn(
        argv,
        gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_MERGE,
    )?;
    // By its PID: the subprocess object can't go to another thread.
    let pid = child
        .identifier()
        .map(|p| p.to_string())
        .unwrap_or_default();
    let handler = cancel.connect_cancelled(move |_| {
        if !pid.is_empty() {
            let _ = std::process::Command::new("kill")
                .args(["-TERM", &pid])
                .status();
        }
    });
    let result = follow(&child, argv[0], line).await;
    if let Some(h) = handler {
        cancel.disconnect_cancelled(h);
    }
    if cancel.is_cancelled() {
        return Err("stopped".into());
    }
    result
}

async fn follow(
    child: &gio::Subprocess,
    name: &str,
    mut line: impl FnMut(&str),
) -> Result<bool, String> {
    let stdout = child
        .stdout_pipe()
        .ok_or_else(|| format!("{name}: no output pipe"))?;
    let lines = gio::DataInputStream::new(&stdout);
    loop {
        match lines.read_line_future(glib::Priority::DEFAULT).await {
            Ok(Some(bytes)) => line(String::from_utf8_lossy(&bytes).trim_end()),
            Ok(None) => break,
            Err(e) => {
                line(&format!("(reading the output failed: {e})"));
                break;
            }
        }
    }
    child
        .wait_future()
        .await
        .map_err(|e| format!("{name}: {e}"))?;
    Ok(child.is_successful())
}
