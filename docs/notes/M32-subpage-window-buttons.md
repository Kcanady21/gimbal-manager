# M32: One set of window buttons on Settings drill-in pages

Built by Claude, Dec 10, 2026. Kyle: "Go ahead and Build M32, but the
release will actually be 0.40.4". The brief is
`../gimbal-manager-prompts/M32-subpage-window-buttons.md`. Logs and the
screenshot are in `../gimbal-nix-prompts/m32-logs/`.

Version: Gimbal Manager 0.40.4, RELEASED Dec 10 (Kyle: "Release 0.40.4"): tag `v0.40.4` at `3274f92`; gimbal-nix main=stable=`9b9318f` (input bump, CHANGELOG 0.40.4 and "Gimbal OS f18147d." under 0.40.3). Kyle's whole system built with it (`gimbal-manager-0.40.4`). Binary cache not published.

## Why

Kyle opened the Manager from the welcome and went to Settings → Drives →
Nvme-Storage-1. A second row of minimize / maximize / close buttons appeared
on the drive page's header, under the window's own header. The welcome
wasn't the cause, because it presents the same window. The drive page built a
plain `adw::HeaderBar::new()`, which shows the window's buttons by default.
In this window that header sits under the main header (Settings / Store /
Library), which already has them.

## What was built

- **SW1:** the drive page (`drives_page.rs`) and History's `subpage()`
  (`history_page.rs`, used by Earlier systems and the history's diff) build
  their header with `show_start_title_buttons(false)` and
  `show_end_title_buttons(false)`.
- **SW2:** the Store's `app_page::nav_page` also hides the start buttons (it
  already hid the end ones), so a layout with buttons on the left doesn't
  double up there either.
- **SW3:** `tests.rs` `assert_one_set_of_window_buttons` walks the whole
  window. Only the window's own header may show title buttons; headers
  inside an `adw::Dialog` are skipped, because a dialog's close button is
  its own. Two tests use it:
  `a_drive_page_has_no_second_set_of_window_buttons` and
  `a_history_page_has_no_second_set_of_window_buttons`.

Every other `adw::HeaderBar::new()` in gm-ui is inside a dialog. The
welcome's pages are its own window. Both were left alone.

## Verified

- **The tests catch the bug.** I ran both tests without the fix
  (`m32-logs/m32-red.log`) and both failed, naming the page:
  `header bars with the window's buttons: ["Storage", "the window"]` and
  `["Earlier systems", "the window"]`. With the fix, both pass.
- **`scripts/check.sh` passes** (`m32-logs/m32-check.log`): fmt, clippy,
  every test on a private headless Mango (gm-ui 188 passed), the release
  build and `cargo deny check`.
- **Live check.** The release binary ran on a private Broadway display
  (`:33`), with a private bus and scratch `XDG_*` under
  `/tmp/gimbal-m32-live`, using a fake drive list with
  "Nvme-Storage-1". I opened Settings → Drives → Nvme-Storage-1. The window
  shows one row of buttons, in the top header only
  (`m32-logs/drive-page-after.jpg`). Everything I started was stopped by
  PID.

## Not checked

- Kyle's own desktop (Mango with Noctalia's theme), after the release.
- A History drill-in and a Store app page by eye. The test covers History;
  the Store's pages already hid the end buttons.
