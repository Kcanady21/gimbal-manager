# M38: an update icon that stays until the update is installed

Built Dec 19, 2026 by Claude (Opus 5.5) on Kyle's "Build M38", from
`gimbal-manager-prompts/M38-update-indicator.md`. Version 0.71.0 (bumped in
this build so gimbal-nix's service can tell which Gimbal Manager has the
flag).

**Released Dec 19** on "Release M38": tag `v0.71.0` at `f8b6274`; gimbal-nix
`83e475e` (the service) + `decaa47` (input bump, What's new), main = stable
= `decaa47`; Kyle's system built from it (not switched) with the service in
`graphical-session.target.wants`; package cache `b74ddaf` (14 paths, with
gimbal-manager-0.71.0), verified.

## What was built

- **U1, the icon**: `gimbal-manager --update-indicator` (`crates/gm-ui/src/
  indicator.rs`). A StatusNotifierItem plus a `com.canonical.dbusmenu`
  menu, all through gio's D-Bus (no new crate). It owns the bus name
  `org.kde.StatusNotifierItem-PID-1` only while something is waiting;
  releasing it takes the icon off every tray.
  - Icon: Adwaita's `software-update-available-symbolic` (attention:
    `software-update-urgent-symbolic`), Gimbal Manager's own icon if the
    theme has neither. Status `NeedsAttention` when Gimbal OS needs space,
    hit the kernel guard or failed to build; `Active` otherwise (a skipped
    prepare isn't a problem).
  - Tooltip: the notice's words ("Updates are ready: Gimbal OS and 2
    apps.") and Gimbal OS's line: "Gimbal OS: ready to install (about a
    minute).", "Gimbal OS: downloads and builds when you install it.", or
    the prepare's message (space, kernel, skip, failed builds).
  - Click: Gimbal Manager on the Library (the notice's own `open_with`).
    Menu: Open Library, Remind me tomorrow (until 06:00 the next morning;
    before 03:00 that's the same day's 06:00, still "the night before"),
    nothing else.
  - Re-checks: hourly (the newest Gimbal OS by `git ls-remote`, at most
    once an hour, a failed ask counting too), and at once when the
    installed `flake.lock`, the prepare's `state.json`, the weekly check's
    caches or `auto-update.json` change (2 s debounce).
  - No tray: it waits on a name watch for `org.kde.StatusNotifierWatcher`
    and registers when it appears, and again after a tray restart.
- **One count for both**: `gm_core::update_icon::Waiting` and
  `weekly::waiting_from` (apps, firmware, a newer Gimbal OS, space, the OS
  line). The Saturday notice (`--notify-updates`) now uses it too; its
  words are unchanged.
- **U2**: nothing new in gimbald. The Library and the notice already ask
  `git ls-remote` as the user (no root, no build), so the icon's hourly
  check uses the same `library_page::latest`. The brief's "own D-Bus call"
  isn't needed.
- **U3**: gimbald's `moment_ok` returns `Skipped::{Battery, Metered}`; the
  prepare records `"skipped"` in `state.json` with "Not prepared last
  night: the computer was on battery. It tries again tonight, or install it
  now." It never overwrites a record that's already prepared for that
  version. Its return text is unchanged. Library's Gimbal OS row and the
  tooltip show the message.
- **U4**: the Saturday notice is unchanged (once, from Saturday 06:00).
- **U5** (gimbal-nix, `desktop/update-check.nix`): user service
  `gimbal-update-indicator`, `WantedBy=graphical-session.target`,
  `Restart=on-failure`, `ConditionPathExists=!%h/.config/gimbal-manager/
  update-icon-off`, only with Gimbal Manager 0.71.0 or newer (an older one
  would open its window instead).
- **U6**: Library → Gimbal OS → "Show an icon in the bar when updates are
  ready" (on by default). Off writes `~/.config/gimbal-manager/
  update-icon-off` and `systemctl --user stop`s the service; on removes it
  and starts it. The running icon also sees the file and exits. In the
  tests' stand-in folder these files live in the folder, never in
  `~/.config`.

## Checks

- `scripts/check.sh` passes (fmt, clippy, tests on a private headless
  Mango, release build, deny): `m38-logs/check-run2.log`. New tests:
  gm-core `update_icon` (3: the shared words, Gimbal OS's line from the
  prepare, Remind me tomorrow's time), `sysupdate::a_skipped_prepare_
  says_why`; gimbald's `a_prepare_records_…_the_wrong_moment` now checks
  the battery and metered records; UI `a_skipped_prepare_says_why_and_
  the_update_icon_has_a_switch` and `indicator::tests` (the menu layout's
  D-Bus types).
- **Live** (`m38-logs/live-check.sh`, run 3 in `live3.log` and `live3/`):
  a private headless Mango, a scratch session bus, scratch `XDG_*`, a
  scratch Noctalia 5.7 with Gimbal's `gimbal.toml`, the release build
  against a stand-in folder (one release behind, a prepare skipped for the
  battery, 2 apps):
  1. Started before any tray: no watcher, waits quietly.
  2. Noctalia starts: "a tray is running", registered; the icon is in the
     bar's tray (`1-icon-in-the-tray.png`); Status Active, the tooltip
     says "Updates are ready: Gimbal OS and 2 apps." / "Not prepared last
     night: the computer was on battery. …".
  3. Activate (the tray's click) opened Gimbal Manager on the Library
     (`2-click-opens-library.png`, "A newer version is available").
  4. The menu's layout: Open Library, Remind me tomorrow. Remind me
     tomorrow → hidden until Sun 06:00, gone from the tray
     (`3-remind-me-tomorrow.png`); back once the reminder was cleared.
  5. The lock moved to the newest version and the apps were done: gone
     (`4-installed-icon-gone.png`).
  6. A newer version published: still gone right after, back after the
     hourly ask (the hour shortened to 15 s), "Gimbal OS: downloads and
     builds when you install it."
  7. The off file: the program exits, the tray is empty.
  Nothing was left running (checked by environment afterwards). The
  scratch Noctalia asked a scratch keyring for a password on the private
  display (seen in the screenshots); that's the test setup, not M38.
- gimbal-nix: with this tree as `gimbal-manager` the unit renders with
  `ExecStart=…gimbal-manager-0.71.0/bin/gimbal-manager --update-indicator`;
  with 0.70.0 (today's input) there is no unit.

## Not seen (Kyle's hand test after release)

- Hovering for the tooltip and right-clicking for the menu in Noctalia
  (a headless Mango has no pointer); both were driven over D-Bus.
- The real nightly prepare skipping for the battery (gimbald's test
  covers the record).
- Waybar/KDE trays (only Noctalia's was run).
