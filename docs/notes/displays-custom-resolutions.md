# Displays: custom resolutions (0.61.0)

Asked by Kyle, Dec 16, 2026: a 2256 × 1504 entry for his desktop's
monitors, the Framework laptop's size, which the monitors don't list. It
had to be only for his PC, so it's a feature whose list is kept on each
computer: nobody else gets an entry unless they add one. Built by Claude
(Kyle: "Build it yourself and release 0.61.0"). This replaces M2's DS5
line "custom modes … are left out".

## What was built

- **gm-core `displays.rs`**: `CustomResolution` (the screen's make, model,
  serial and connector, width, height, refresh in mHz), `CustomResolutions`
  (schema 1: parse, text, `for_screen`, `add`, `remove`), `parse_custom`
  (width 320–15360, height 200–8640, 1–500 Hz, decimals allowed, "Hz"
  allowed) with plain-words errors, and `with_custom` (the screen's modes
  plus its custom ones, each once). A custom resolution belongs to a screen
  by make, model and serial, and by its connector too when the screen is
  told apart by connector (Kyle's twin Element Labs monitors), so each twin
  has its own list.
- **gm-system `displays.rs`**: `Paths.custom_json` =
  `~/.config/gimbal/custom-resolutions.json`; `custom_resolutions` reads it
  (missing or unreadable = none), `save_custom_resolutions` writes it whole
  (temp file + rename).
- **gm-ui `displays_page.rs`**: More options (now always shown) has
  **Custom resolutions** with **Add…**. The dialog asks for width, height and
  refresh rate (60 to start), checks as you type and turns Add on only when
  the resolution can be added; it says why not ("This screen already offers
  that resolution.", "That resolution is already added.", the range
  messages). Added ones show under the row with Remove, and in the
  Resolution list as "2256 × 1504 (custom)". Adding doesn't change the
  screen: pick it, Apply, and the usual "Keep these display settings?"
  goes back by itself after 15 seconds if the screen can't show it.
  Removing one that's picked but not applied goes back to the recommended
  resolution.
- **Settings search**: "Custom resolutions" (custom, resolution, mode, size,
  pixels, add).
- Applying needed no change: gm-system already sends a custom mode when the
  screen doesn't list the size, and the saved `monitor_rule` (width, height,
  refresh) makes Mango ask for the same custom mode at every start
  (`src/manage/monitor.c`: a rule size not in the list →
  `wlr_output_state_set_custom_mode`). wlroots 0.20 reports a custom mode in
  use as a mode of its own, so the page shows it as the current one.

## Checks

- gm-core test `custom_resolutions_are_checked_kept_per_screen_and_listed_once`
  (parsing, twins kept apart, duplicates and listed sizes refused, the file
  read back, the merged list).
- UI test `a_custom_resolution_is_added_used_kept_and_removed` on the
  stand-in screens: the dialog's Add off at first, add 2256 × 1504 to the
  LG only, the errors, the laptop panel without it, pick + Apply + Keep →
  `monitors.conf` has `width:2256,height:1504,refresh:60.000`, still shown
  as current after the reload, Remove, and an unapplied pick removed goes
  back to 2560 × 1440 at 143.86 Hz.
- `scripts/check.sh` passed (fmt, clippy `-D warnings`, 1,139 tests on a
  private headless Mango, release build, `cargo deny check`).
- Live look on a private Broadway display (`gtk4-broadwayd :7`, stand-in
  screens through `GIMBAL_MANAGER_FAKE_APPS`, scratch `XDG_*`): More
  options shows "Custom resolutions" with Add…; the dialog opens with Add
  off; on the laptop panel 2256 / 1504 / 60 says "This screen already
  offers that resolution." with Add still off. Picking the LG crashed
  Broadway every time (`broadway-output.c:458 … reused_node->consumed`,
  twice, as at M2b), so the LG half was left to the UI test. Everything
  stopped by PID; no `gtk4-broadwayd` left.

## Still open (Kyle's hand check after `gimbal update`)

- Settings → Displays → a monitor → More options → Custom resolutions →
  Add… → 2256, 1504, 60 → Add; pick "2256 × 1504 (custom)" → Apply. The
  2560 × 1440 monitors are shorter than 1504, so the monitor has to scale
  the picture itself; if it shows black, wait 15 seconds and it goes back.
  Keep, then sign out and in: it should still be 2256 × 1504.

## Released

Dec 16, 2026 as v0.61.0 (Kyle: "Build it yourself and release 0.61.0"):
tag `v0.61.0` at `098e89c` (feature `a7ac1aa`), pushed with main.
gimbal-nix main=stable=`0cb8132` (input moved to v0.61.0, only that input
relocked, CHANGELOG 0.61.0 and "Gimbal OS 5d135ea." under 0.60.0). Kyle's
system built without switching (`gimbal-manager-0.61.0`). Package cache
gimbal-cache `d0940ca` (14 paths, secret not in the output, signatures verified from Pages).
