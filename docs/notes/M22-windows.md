# M22: Settings → Appearance → Windows

Built by Claude, Dec 7, 2026. Kyle: "Build as written". The brief is
`../gimbal-manager-prompts/M22-windows.md`, with Kyle's answers: a group in
Appearance; see-through as a simple switch with today's default; an
intuitive GUI with no text input; and a default-layout picker. The Mango side
is `../mango-prompts/A2-side-gaps.md`. Logs and screenshots are in
`../gimbal-nix-prompts/m22-logs/`.

Version: Gimbal Manager 0.31.0, released Dec 7 (Kyle: "Release 0.31.0"):
- tag `v0.31.0` at `5fc881f`;
- Mango `local/side-gaps` = `bcc6ac7b`, pushed to Kcanady21/mango;
- gimbal-nix main=stable=`86bf04f` (with `3975641`), with Mango relocked to
  it, and `m22-logs/relock.log`, `deploy-release.log` and
  `publish-cache-86bf04f.log` (signed: gimbal-manager and Mango).

## What was built

- **gm-core `appearance.rs`:**
  - **`Windows`:** border, roundness, one window plain, gaps between windows
    (one or across/down), outer gaps (same, pairs or each side),
    see-through, the default layout;
  - **read from and written to `appearance.conf`** with the cursor and other
    lines kept. Only what differs from Gimbal's config is written;
  - **a marker line** (`# Gimbal Manager windows: outer=… inner=…`) says
    how the gaps were chosen, so two equal pairs don't come back as "the
    same all round";
  - **gap-mode switching** keeps the first value (top, or left);
  - **ranges:** border 0–20, roundness 0–24, gaps 0–100;
  - **Mango's 15 layouts in words.** A tag rule for one workspace (not
    `id:*`) is left alone.
- **`windows_group.rs`**, the Windows group in Settings → Appearance:
  - **a live preview:** a screen with the bar and three windows, with
    borders, corners and gaps to scale, in the accent color;
  - **sliders** (value beside each, keyboard arrows step by 1) for border
    width, corner roundness, gaps between windows, and each outer gap;
  - **No border or gaps with one window**; **Different across and down**;
  - **Gaps around the edges:** three linked buttons with small pictures
    (Same all round / Top & bottom, left & right / Each side), with the
    matching sliders, and the note "The top gap is measured from below the
    bar.";
  - **Show what's behind see-through windows** ("Uses more graphics
    power", off as today) and **Blur it** (shown when that's on);
  - **Default layout:** pictures drawn for each layout, 10 shown and 5
    vertical ones behind **More layouts**, with a line of words and "Every
    workspace switches to it now…";
  - **Back to Gimbal's window look** (the pointer style stays).
  - A slider writes once it settles (250 ms after the last move); switches,
    buttons and pictures write at once.
- **Mango A2:** `gap_outer_top|bottom|left|right` (see A2's notes).

## Different from the brief, or found while building

- **Scrolling the page moved sliders.** Turning the mouse wheel over the
  Border width slider set it to 0 (seen in the VM). The sliders now use
  Mouse & touchpad's fix (M8): the wheel scrolls the page unless the slider
  was clicked or tabbed to.
- **The gap-mode buttons got a row of their own.** Beside the title they
  squeezed it into a narrow column in a small window (VM).
- **The pointer and the window lines share `appearance.conf`.** M20's
  pointer writes keep the window lines, and the other way round (tested).
- **Gimbal's default layout is set per workspace in its config**
  (`tag_rule=id:N`). The page writes `tag_rule=id:*`, which Mango applies
  after them, so it wins.

## Checks

- **[observed] `scripts/check.sh` passes** (`check.log`).
  - **gm-core: 284 (1 new):** every mode both ways, the marker, mode
    switching, inner across/down, one window plain, hand-written files,
    ranges, unknown layouts, a one-workspace tag rule kept.
  - **UI: 158 (1 new):**
    - the group as shipped (nothing written);
    - a slider dragged three times written once, after it settled;
    - each side, same all round and pairs, with their sliders;
    - across and down;
    - one window plain;
    - see-through on, clear, off;
    - a layout from the pictures and one behind More layouts;
    - the pointer kept beside the window lines;
    - read back from the file;
    - a failed write;
    - Back to Gimbal's window look;
    - the AI-off walk.
- **[observed] Step 0** (`step0-laptop.log`, `step0-vm.log`, `screens/m22-*`).
- **[observed] The build VM** (gimbal-manager from this tree, Mango from
  `local/side-gaps`, autologin; `vm-1-page.log`, `vm-2-layouts.log`,
  `screens/m22-vm-*`). These were two tiled terminals and the page floating,
  every value set from the page:
  1. **The group** (`windows-group`); the wheel scrolled the page without
     changing a slider (`wheel-scrolls-the-page`).
  2. **Border width to 0** (keyboard Home): every window's border went at
     once (`border-0`).
  3. **Each side, top 40, bottom 0, left 10, right 80:** the windows sat at
     left 10, top 74 (34 + 40), right edge 1456 and bottom edge 864, exactly
     (`each-side-40-0-10-80`).
  4. **Same all round** kept 40: left 40, top 74, right edge 1496, bottom
     edge 824 (`same-all-round-40`).
  5. **See-through:**
     - on wrote `blur_optimized=0`, and a floating terminal over the page
       showed it blurred (`see-behind-blurred`);
     - Blur it off wrote `blur=0`;
     - off took both out.
  6. **Default layout:** Traditional, then Scroller, from the pictures.
     All nine workspaces switched at once (`S`), and the terminals became
     scroller columns (`layout-scroller`).
  7. **Back to Gimbal's window look:** the file removed, every workspace
     back to dwindle, the windows back to where they started
     (`back-to-gimbal`).
  - **Afterwards** (`restore.log`):
    - the file removed and the test windows closed;
    - the test mouse unplugged;
    - the VM back on gimbal-nix `d493580` (its own Mango);
    - synced and powered off; SSH stopped answering.
- **Not checked:**
  - **The clear-glass switch shown on screen from the page.** The click
    raised the page above the floating terminal; step 0 showed `blur=0`.
  - **The graphics cost of showing what's behind** on the laptop's 780M
    (Kyle).
  - **Per-side gaps in layouts other than dwindle.**

## Real hardware (Kyle, on the laptop)

1. Gaps and borders as you like them, including different top and bottom.
2. Show what's behind see-through windows, with and without blur; whether
   anything stutters (`/sys/class/drm/card*/device/gpu_busy_percent`).
3. A different default layout, then back.
