# M23: Apps asking to run in the background

Built by Claude, Dec 7, 2026. Kyle: "Build as written" (BG3 a notification,
BG4 the first request allowed and remembered, both as written). The brief is
`../gimbal-manager-prompts/M23-background-portal.md`. Logs and screenshots
are in `../gimbal-nix-prompts/m23-logs/`.

Version: Gimbal Manager 0.32.0, released Dec 7 (Kyle: "Release 0.32.0"):
- tag `v0.32.0` at `f0e2ba8`;
- gimbal-nix main=stable=`2a0134b` (with `f06e8fc`), and
  `m23-logs/relock.log`, `deploy-release.log` and
  `publish-cache-2a0134b.log` (gimbal-manager signed). The release build is
  the same store path the VM checks used (`bvn8510…-gimbal-manager-0.32.0`).

## What was built

- **gm-core `background.rs`:**
  - Mango's client list (`mmsg get all-clients`) → the portal's app states:
    an app with a window is running (1), the focused one active (2);
    minimized windows count; apps not listed are in the background (0);
  - the question's words: "**Flatseal is running in the background**",
    "It has no open window. Let it keep running?";
  - the answers: **Let it run** → allow (1), **Stop it** → forbid (0),
    dismissed or expired → this time only (2);
  - `added_by_app`: an autostart file with `X-Flatpak=` was written by the
    portal.
- **`crates/gimbal-portal`** (new; `#![forbid(unsafe_code)]`, no GTK): a
  session-bus service, `org.freedesktop.impl.portal.desktop.gimbal-manager`,
  started by D-Bus. At `/org/freedesktop/portal/desktop` it implements
  `org.freedesktop.impl.portal.Background`:
  - **`GetAppState`** from `mmsg get all-clients` (Mango's socket found as
    gm-system finds it);
  - **`RunningApplicationsChanged`** when the states change;
  - **`NotifyBackground`** as a notification through
    `org.freedesktop.Notifications`, with the two actions, Gimbal Manager's
    desktop entry and the app's icon. It never expires on its own. The
    answer comes from `ActionInvoked` or `NotificationClosed`. A `Request`
    object at the handle lets the frontend close it (the notification is
    closed, and the answer is "this time only");
  - **no notification server** → "this time only" at once;
  - `EnableAutostart` (no longer called by the frontend) answers false;
  - exits after 5 minutes with nothing pending; D-Bus starts it again.
- **Packaging:** `packaging/portal/gimbal-manager.portal`
  (`Interfaces=org.freedesktop.impl.portal.Background;`) and the D-Bus
  service file, installed by the flake into `share/xdg-desktop-portal/portals`
  and `share/dbus-1/services`.
- **Startup apps:** an entry the portal wrote says "**Added by the app ·**"
  before its usual words, with the app's real name and icon (from GIO, by the
  Flatpak id's desktop file).
- **Privacy:** the "Run in the background" switch now says "Keep running with
  no window open, and start at login if it asks. Off: stopped when its last
  window closes."
- **gimbal-nix `flake.nix`:** `xdg.portal.extraPortals` gets the
  gimbal-manager package, and `xdg.portal.config.mango` names it for
  `org.freedesktop.impl.portal.Background`. Everything else stays as it was
  (`default=gtk`; GTK's Access backend is used for "ask").

## Different from the brief, or found while building

- **State changes are found by checking every 5 seconds** (the brief said
  Mango's focus stream plus every 10 s). The frontend also checks whenever a
  Flatpak instance starts or stops, so 5 s with no stream was simpler and
  quick enough. The check is one `mmsg` call.
- **No forced restart of `xdg-desktop-portal`** after the switch. The new
  backend is read when the portal starts, which is the next login. The
  flake comment says so. (In the VM it was there after the reboot.)
- **An app instance is asked about once.** The frontend remembers each
  instance it asked about. After "Stop it", an instance that was already
  allowed keeps running; only new instances are stopped. This is
  xdg-desktop-portal's behavior, not ours.
- **The Access dialog was never needed:** with BG4 as written, a first
  request is allowed with no dialog, and "ask" is only stored if someone
  sets it by hand.
- **Found by the tests:** GIO boxes a Rust tuple holding a `Variant` as
  `v`. `GetAppState`, the `NotifyBackground` answer and `Notify`'s
  arguments are built with `Variant::tuple_from_iter` so their signatures
  are right (`(a{sv})`, `(ua{sv})`, `(susssasa{sv}i)`).

## Checks

- **[observed] `scripts/check.sh` passes** (`check.log`): fmt, clippy
  `-D warnings`, gm-core 288, gm-system 45, gimbald 51, the UI 159 (headless),
  gimbal-portal 2, the release build, `cargo deny`.
  - New tests: gm-core `background` (states from an `all-clients` answer,
    the words, the three answers, `X-Flatpak` files) and `startup`'s
    `portal_written_entries`; the UI test
    `startup_shows_apps_that_added_themselves`.
  - **gimbal-portal's tests** run it on a private `dbus-daemon` with a
    stand-in `mmsg` and a stand-in notification server: the states and the
    signal; the question answered with Let it run (1), Stop it (0),
    dismissed (2), closed by the frontend (2, and the notification closed);
    a stray action for another notification is ignored.
- **[observed] Step 0** (`step0-laptop.log`, `step0-vm.log`,
  `xdp-source.log`).
- **[observed] The build VM** (gimbal-manager from this tree with the
  gimbal-nix change; `deploy-vm.log`, `vm-*.log`, `screens/m23-*`):
  1. **The Background portal is exported** (version 2) and `gimbal-portal`
     was started by D-Bus (`vm-1-portal.log`).
  2. **Flatseal** (installed `--user` from Flathub, `vm-0-flatseal.log`)
     **asked to run in the background with autostart**
     (`vm-2-request.log`): allowed; the store says yes;
     `~/.config/autostart/com.github.tchx84.Flatseal.desktop` written (with
     `X-Flatpak`); Startup apps lists "Flatseal · Added by the app · Starts
     at login" with its icon (`m23-1`).
  3. **A windowless Flatseal** (`flatpak run --command=sleep`) with no
     permission (`vm-3-notify.log`): the notification appeared on Noctalia
     with Let it run and Stop it (`m23-2`).
     - **Let it run:** the instance kept running; the store says yes.
     - **Stop it** (permission cleared, a new instance): that instance was
       stopped; the store says no.
  4. **Stored "no"** (Privacy's switch off, `m23-7`): a new windowless
     instance was stopped at the next check, with no question.
  5. **Afterwards** (`vm-4-cleanup.log`, `restore.log`): Flatseal, its
     runtimes and the Flathub remote removed; the store's background table
     empty; `~/.config/autostart` removed; the VM back on gimbal-nix
     `86bf04f` (gimbal-manager 0.31.0, no failed units); powered off after
     `sync`, SSH refused.
- **Not checked:**
  - **A Flatpak app's Wayland app id against its Flatpak id.** Flatseal's
    window was never opened (the test used `--command=sleep`). If an app's
    window reports a different id, Gimbal thinks it has no window and asks
    about it while it is open. Most Flatpaks set their id; some Electron
    apps may not.
  - The answer words (`answer_words`) are in gm-core but nothing shows
    them yet: the notification goes away when answered.
  - Real apps (Discord, Telegram, Steam).

## Real hardware (Kyle, on the laptop)

After the update, log out and back in once (the portal reads its backends at
login).

1. An app you use that has "start at login" or "run in the background" as a
   Flatpak (Discord, Telegram, Steam, a sync tool): turn it on in the app.
   Settings → Startup apps should list it as "Added by the app". Log out
   and in: it starts.
2. Close its window while it keeps running. Within a few seconds the
   notification should appear. Try each answer (Settings → Privacy → the
   app → Run in the background resets it).
3. **Watch for the question while the window is still open.** That would
   mean the app's window id differs from its Flatpak id (the one thing the
   VM couldn't check). Moonlight is a good first try.

## Later fix (0.34.0, Dec 8)

Seen in M25's VM checks: a Flatpak whose window app id differs from its
Flatpak id (gedit: `gedit` vs `org.gnome.gedit`) was asked about while its
window was open. `GetAppState` now also lists each window under the Flatpak
id of its process (from the process's `app-flatpak-<id>-<n>.scope`, or the
sandbox's `/.flatpak-info`). See `M25-flatpak-theming.md`, "Found on the
way".

