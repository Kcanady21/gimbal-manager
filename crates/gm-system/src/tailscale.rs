// SPDX-License-Identifier: GPL-3.0-or-later
//! Tailscale for Settings → Network (gimbal-manager-prompts/M10-network.md,
//! NE10): the `tailscale` command run as the user, who is its operator
//! through Gimbal's recipe, so nothing asks for a password. gm-core reads
//! its output.

use gm_core::tailscale::Status;

/// Runs `tailscale ARGS`: (succeeded, standard output, standard error).
/// `None` when there's no `tailscale` command.
async fn run(args: &[String]) -> Option<(bool, String, String)> {
    let mut argv: Vec<&std::ffi::OsStr> = vec!["tailscale".as_ref()];
    argv.extend(args.iter().map(|a| std::ffi::OsStr::new(a.as_str())));
    let p = gio::Subprocess::newv(
        &argv,
        gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_PIPE,
    )
    .ok()?;
    let (out, err) = p.communicate_utf8_future(None).await.ok()?;
    Some((
        p.is_successful(),
        out.map(|s| s.to_string()).unwrap_or_default(),
        err.map(|s| s.to_string()).unwrap_or_default(),
    ))
}

/// Tailscale's status; `None` when Tailscale isn't installed or its
/// service isn't running.
pub async fn status() -> Option<Status> {
    let (_, out, _) = run(&["status".into(), "--json".into()]).await?;
    Status::parse(&out).ok()
}

/// Whether the local network stays reachable with an exit node.
pub async fn lan_access() -> Option<bool> {
    let (ok, out, _) = run(&["debug".into(), "prefs".into()]).await?;
    ok.then(|| gm_core::tailscale::lan_from_prefs(&out))
        .flatten()
}

/// One of gm-core's commands (`up`, `down`, `set …`).
pub async fn command(args: &[String]) -> Result<(), String> {
    match run(args).await {
        None => Err("Tailscale isn't installed.".into()),
        Some((true, ..)) => Ok(()),
        Some((false, out, err)) => Err(gm_core::tailscale::error_words(&format!("{err}\n{out}"))),
    }
}
