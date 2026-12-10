# M33: The window's ✕ closes Gimbal Manager every time

Built by Claude, Dec 10, 2026. Kyle: "Build M33". The brief is
`../gimbal-manager-prompts/M33-close-button.md`. Logs and screenshots are in
`../gimbal-nix-prompts/m33-logs/`.

Version: Gimbal Manager 0.40.5, RELEASED Dec 10 (Kyle: "Release 0.40.5"):
tag `v0.40.5` at `aa07a58`; gimbal-nix main=stable=`abb4b36` (input bump,
CHANGELOG 0.40.5 and "Gimbal OS 77d4fe7." under Faster updates again).
Kyle's whole system built with it (`gimbal-manager-0.40.5`). Package cache:
refreshed (gimbal-cache `d54255f`, 9 paths signed gimbal-cache-2, verified).

## Why

Kyle: the ✕ on Gimbal Manager's window does nothing. The main window is
built once and kept (`main.rs` `ui()`; the welcome keeps it too). Its ✕ used
GTK's default, which destroys the window. When the process stayed alive
(the login's welcome copy, `--welcome-at-login`), the next opening showed
the same destroyed window again. It had lost its application (Mango showed
its app id as `gimbal-manager` instead of
`io.github.kcanady21.GimbalManager`), and `gtk_window_destroy` ignores a
window that was already destroyed, so the ✕ did nothing. Reproduced with
0.40.1 on a private headless Mango with Kyle's settings.

## What was built

- **CL1** (`window.rs`): the main window is built with
  `hide_on_close(true)`. The ✕ hides it; shown again it is still the app's
  window and its ✕ works.
- **CL2** (`window.rs`, `welcome.rs`): `window::idle` / `quit_when_idle`.
  The app quits when no window of its own is visible and nothing is counted
  in the new `Ui::staying`. It quits through `Ui::app` (also new), not
  `ui.window.application()`. The main window's close runs it on idle. The
  welcome's close and the end of its installs run it in place of
  `maybe_quit` (removed). `welcome::stay` / `leave` count the welcome while
  it has stepped aside for the main window (so closing Manager brings the
  welcome back instead of quitting) and while its installs run. Never quits
  with the tests' stand-in apps source.
- **CL3** (`main.rs`): `Launch` hands the command line's flags to the first
  activation only; `activate()` opens what the flags ask for (the
  `connect_activate` body, with the 25 Settings-page flags in a `PAGES`
  table). A later plain launch shows the main window instead of re-running
  the first launch's `--welcome-at-login`. Page flags already reached a
  running copy through their D-Bus actions; `--store` had none, so it
  gained an `app.store` action and the same remote path.
- **CL4** (`tests.rs`): three tests.
  - `closing_the_window_works_every_time_it_is_opened`: three close/show
    rounds; each close hides the window, which keeps its application and
    stays in `gtk::Window::toplevels()`.
  - `the_app_is_idle_only_when_nothing_is_shown_or_staying`: not idle with
    the window or the welcome shown, or with a stay counted; idle once both
    are gone.
  - `a_later_launch_opens_what_it_asks_for`: the flags come back once; a
    later plain activation shows the window on Settings; `--library` and
    `--keyboard` open their tab and page.
- Version 0.40.5 (`Cargo.toml`, `Cargo.lock`).

## Verified

- `scripts/check.sh`: passes (fmt, clippy `-D warnings`, 191 UI tests on a
  private headless Mango, release build, `cargo deny`), log `check.log`.
  The first full run had one failure, `searching_opens_the_page_at_the_setting`
  ("timed out waiting for the row to reach the top", a scroll wait; log
  `check-run1-flake.log`). It passed alone three times and in the next full
  run. It doesn't touch closing or launching, so it's a timing flake under
  load, not M33.
- The three new tests fail with the fixes undone (hide_on_close off,
  `idle` ignoring `staying`, `Launch::args` handing the flags back every
  time): "round 1: the window lost its application", "the welcome stepped
  aside and will come back", "the flags came back a second time". They pass
  with them.
- Live check (`live.sh`, `live.log`, screenshots): the release build on a
  private headless Mango (`~/mango/build-local/mango`, Kyle's
  `config.conf` without exec/source lines plus `appearance.conf`, the
  traditional layout), private bus, scratch `XDG_*`, every command through
  `mango-prompts/tools/nested-run`, clicks through Mango with
  `M33-vpointer.c` (one virtual pointer kept alive):
  - `--welcome-at-login`, then `app.keyboard` and a click on the ✕, three
    rounds in one process: each ✕ closed Manager, and each time it opened
    with app id `io.github.kcanady21.GimbalManager` (0.40.1: the second ✕
    did nothing, app id `gimbal-manager`).
  - A plain `gimbal-manager` while the login copy ran: Manager's window
    opened (0.40.1 brought the welcome back). `--store`: the Store tab
    (`store.png`).
  - With Manager closed, closing the welcome ended the process (exit 0).
  - A fresh launch and one ✕: the process ended (exit 0).
  - Mango, the pointer helper, the bus and the apps were stopped by PID;
    nothing left running.

## Not checked

- Kyle's own desktop and the laptop: the real login copy after an update,
  and the ✕ on a window snapped left on DP-3 as Kyle's was.
- The welcome stepping aside for real (`step_aside` is skipped with the
  stand-in apps source): closing Manager after the welcome's "Settings" /
  "Show me" should bring the welcome back, not quit. Put it on Kyle's
  hand-test list.
- A second launch now logs GLib's "did not unregister from D-Bus" warning
  on the `--store` path, as every other page flag's remote path already
  did. Harmless; unchanged.
