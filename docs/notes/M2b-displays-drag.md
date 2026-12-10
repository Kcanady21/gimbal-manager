# M2b: dragging a screen keeps the picture's size and snaps as it moves (Kyle, Dec 10)

Kyle: "when you're dragging the displays in gimbal manager they do a weird
enlarging and shrinking thing and they don't snap at all while moving."
Brief: `../gimbal-manager-prompts/M2b-displays-drag.md`.

## What was wrong

- **Growing and shrinking.** `draw()` fitted the zoom and origin to all the
  screens on every frame. Dragging a screen changes how much room the screens
  take up, so every frame had a new zoom and the whole picture swelled and
  shrank. The drag also divided the pointer's offset by that latest zoom, so
  the screen drifted from under the pointer.
- **No snap while moving.** The drag set the raw position; `displays::snap`
  ran only on release, so until then the screen floated over the other one.

## What changed (`crates/gm-ui/src/displays_page.rs`)

1. While a drag runs, `draw()` uses the zoom and origin saved when it began
   (`fit()` is now its own function, used only when no drag is running). The
   drop clears the drag and the picture is fitted again.
2. Each move goes through `drag_screen`, which snaps the position from the
   drag's start plus the pointer's offset against the other screens (the same
   `place_snapped` the drop uses), so the screen is always drawn touching
   another and never overlapping. The layout isn't moved back to 0,0 until the
   drop, so nothing shifts under the pointer.
3. `begin_drag` starts a drag (selects the screen); the gesture and the tests
   both use it. A press on empty space clears any drag.
4. `draws` counts draws, for the tests (like `keep`).

## Verified

- `scripts/check.sh` passes: fmt, clippy, tests on a private headless Mango
  (UI 186, gm-core 364, gimbald 53), release build, cargo deny.
- New test `a_screen_snaps_while_dragged_and_the_picture_keeps_its_size`:
  begins a drag on DP-1, moves it over the panel and then below it; after
  each move the layout is valid (touching, no overlap), the screen is at the
  snapped spot (200, 1003 below the panel), a real draw happens and the zoom
  is the drag's starting one; after the drop the screen is where it was last
  drawn and the picture is fitted again (a different zoom).

## Still to see

- **A hand drag.** Broadway (the private display the live checks use)
  crashes on a drag in this page: `gtk4-broadwayd` aborts with
  `broadway-output.c:458: assertion failed: (!reused_node->consumed)`. The
  released 0.40.1 crashes the same way, so it's Broadway, not this change.
  Kyle: drag a screen slowly around the other in Settings → Displays; the
  picture should keep its size and the screen should stay on the other's
  edges and line up within 48 px.

## Released

Dec 10 as v0.40.2 (Kyle: "Release 0.40.2"):
- `6555e0f` bumps the version; tag `v0.40.2` (annotated) there, main pushed;
- gimbal-nix main=stable=`0effe2e` (the input at v0.40.2, a changelog section,
  and "Gimbal OS df5c6b5." added under 0.40.1), pushed;
- Kyle's system built with it without switching (`nixos-system-kyle-desktop`
  at `mv8pzng6…`, `gimbal-manager-0.40.2` at `153f1dwn…`).

No VM deploy, no cache publish. The next release adds "Gimbal OS 0effe2e."
under 0.40.2 in CHANGELOG.md.
