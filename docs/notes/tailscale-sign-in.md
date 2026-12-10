# Tailscale's Sign in: the page now comes forward (Kyle, Dec 10)

Kyle: after installing Tailscale from the welcome it shows in Settings → Network, but
"Sign in…" does nothing and the switch is grayed out.

## What was wrong

- **The switch** is grayed out on purpose while Tailscale is signed out (there's
  nothing to turn on yet). Nothing said so: the subtitle was just "Signed out".
- **Sign in… did work, out of sight.** On the desktop, tailscaled's log shows both of
  Kyle's clicks (06:29:26 and 06:29:31) and an AuthURL a second later each time; Zen's
  history shows both login pages opened (06:29:28, 06:29:33). Manager opened them with
  `gio::AppInfo::launch_default_for_uri(url, None)`: no launch context, so no
  xdg-activation token. Zen was already running, so it added a tab in its own window,
  and Mango (`xdg-activation.c`) only raises a window whose token came from the
  focused surface. Without one it at most marks the window urgent.
- Each click also ran another `tailscale up`, which made a new login URL and left one
  more `tailscale up` waiting (two were still running).

## What changed (`crates/gm-ui/src/network_page.rs`)

1. The page opens through `gtk::UriLauncher` with Manager's window, as the Store and
   Sharing pages already do: GDK asks Mango for an activation token from the focused
   window, and the browser comes forward.
2. If Tailscale already has a sign-in page (`AuthURL` in its status), that page opens;
   `tailscale up` runs only when there's none.
3. The page says what's happening: "Tailscale's sign-in page is opening in your
   browser.", "Starting Tailscale's sign-in…", "Tailscale didn't give a sign-in page.
   Try again in a moment." or "Couldn't open the browser: …".
4. The switch's subtitle while signed out: "Signed out · Sign in to turn it on".

## Verified

- `scripts/check.sh` passes (UI 185 on a private headless Mango; one run hit a timing flake in `searching_opens_the_page_at_the_setting`, which passed 3/3 alone and in the rerun). `tailscale_signed_out_then_exit_nodes` now
  checks: with an AuthURL, Sign in opens it and runs no `up`; without one, it runs `up`;
  the new subtitle and status line.
- Diagnosis on the desktop: `tailscale status --json` (NeedsLogin, AuthURL set, operator
  kyle), `journalctl -u tailscaled`, Zen's `places.sqlite` (read-only).

## Still to see

- Live on the desktop: click Sign in… with Zen open on another tag and check Mango
  brings it forward. Zen (Firefox) passes the token to its running instance; not seen
  here because UI checks never run on Kyle's display.
- Same pattern, not changed: `drives_page.rs` "Open in Files" also launches with no
  context.

## Released

Dec 10 as v0.40.1 (Kyle: "Release it"):
- `5b926f5` bumps the version; tag `v0.40.1` (annotated) there, main pushed;
- gimbal-nix main=stable=`df5c6b5` (the input at v0.40.1, a changelog section, and
  "Gimbal OS 4d0f0c2." added under the Dec 10 Gimbal OS section), pushed;
- Kyle's system built with it without switching (`nixos-system-kyle-desktop` at
  `z453a70r…`, `gimbal-manager-0.40.1` at `r6ynzda3…`).

No VM deploy, no cache publish. The next release adds "Gimbal OS df5c6b5." under 0.40.1
in CHANGELOG.md.
