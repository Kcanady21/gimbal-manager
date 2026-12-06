# M2: the Displays page

Built by Claude, Dec 5, 2026 (Kyle: "Build as written"). Brief:
`../gimbal-manager-prompts/M2-displays.md` (DS1–DS15, Claude's defaults).
Logs are in `../gimbal-nix-prompts/m2-logs/`. Gimbal Manager 0.11.0
(local); gimbal-nix `9f9dda1`, `ee38844`, `7256000` (local).

## What was built

- **gm-core `displays.rs`:** screens and modes; names (DS3: "Built-in
  display", make and model, the connector added for twins); the identity
  rule (DS10: make/model/serial, or the connector for a value with `,`
  `#` `&&` or a control character, no make or model, or a twin); a rule's
  fields; resolutions, refresh rates (rates within 0.01 Hz are one),
  scales (100–200 % plus the current one), rotations; snapping (DS2: edge
  to edge, never overlapping, edges within 48 px line up); `layout_ok`
  (touching, no overlap); `MonitorsFile` (DS9).
- **gm-system `displays.rs`:** a `wlr-output-management` client
  (`wayland-client` 0.31 + `wayland-protocols-wlr` 0.3, pure Rust, MIT) on
  a Wayland connection and thread of its own; its updates reach the main
  loop over a channel (DS8). `test` and `apply` build a configuration with
  every head (mode, or a custom mode when none matches; position;
  transform; scale; adaptive sync on protocol version 4) and wait up to 10
  seconds for the answer. A scale of 0 or less is refused before sending:
  it's a protocol error that ends the connection (found in the tests).
  `save` (temp file, rename, `.bak`); `mirror`/`set_mirror` (DS6).
  `Displays::fake` for the UI tests. `examples/gm-displays` (list, set with
  `--test`/`--save`, mirror).
- **gm-ui `displays_page.rs`:** Settings → Displays between Wi-Fi and AI &
  Agents; `gimbal-manager --displays` (also to an open Gimbal Manager,
  `app.displays`); the app menu's "Displays" entry
  (`packaging/io.github.kcanady21.GimbalManager.Displays.desktop`). The
  arrangement is a drawing area: drag a screen, it snaps (DS2); one screen
  shows none. Rows: Screen, Use this screen (the last one that's on can't
  be turned off: "The only screen that's on"), Resolution ("(recommended)"),
  Refresh rate, Scale, Rotation; More options: Variable refresh rate (with
  the brief's warning, only where the protocol has it) and "Show the same
  picture on" (DS6). Identify shows each screen's name full screen on it
  for 3 seconds. Apply: snaps the layout if a size change left a gap or an
  overlap, asks Mango to test it, applies it, then "Keep these display
  settings?" (Go back / Keep) counting down 15 seconds; only Keep saves
  (DS7). Screens are listed left to right as they sit on the desk.
- **gimbal-nix:** `kyle/gimbal-displays`, a Gimbal-owned Noctalia plugin:
  a bar button that runs `gimbal-manager --displays` (DS12);
  `desktop/displays.nix`: the `gimbal-mirror` user service (wl-mirror
  from `~/.config/gimbal/mirror.json`, at login and when Gimbal Manager
  restarts it).

## Different from the brief, or found while building

- **Mango Displays is no longer loaded** (gimbal.toml `enabled`), though
  its folder and patch stay until the laptop check (DS13). Its watcher
  rewrites `monitors.conf` whenever the layout changes, so it would have
  saved a layout before Keep, undoing "only Keep saves".
- **Saving writes every connected screen's rule**, not only the changed
  ones: their positions depend on each other. Rules for screens not
  connected, other lines (the old plugin's header comment included) and
  fields Gimbal doesn't show (HDR, ICC, custom modes, primary) are kept.
  A rule is replaced in either identity form, so twins saved by
  make/model/serial before move to one rule each by connector.
- **Mirroring is saved and started as it's picked**, not on Apply: it
  isn't a layout and can't black out a screen.
- **Mango ignores the screen a full-screen window asks for**, so the
  mirror service moves the wl-mirror window with `mmsg tagmon` and gives
  the focus back to the source, as the old plugin did.
- **A screen that reports no refresh rate** (a virtual one) gets no
  `refresh:` field: Mango reads `0` as 0.001 Hz.
- **Combo rows report a selection change after their model is replaced**,
  which made the page refill itself forever (found by the UI tests):
  models are now replaced only when the choices change, and a "change" to
  the value already set does nothing.

## Checks

- **[observed] `scripts/check.sh` passes** (`m2-logs/check.log`): gm-core
  133 (10 new: names, identity, rules, modes, sizes, last screen, snapping,
  layout, `monitors.conf` round trip, identity form changes), gm-system 33
  (2 new: the real headless Mango through `headless.sh`: list, a second
  screen added and seen, test, apply and read back mode/scale/rotation,
  scale 0 refused, going back, unplugged; saving and mirroring files),
  gimbald 29, UI 83 (8 new: the page's lists and choices, drag and snap,
  Apply → Keep saves, Go back and the timeout restore and save nothing,
  a refused layout isn't used, the last screen stays on and one screen has
  no arrangement after an unplug, mirroring, the "can't change displays"
  page; the AI-off walk passes with the page in it).
- **[observed] The build VM** (`m2-logs/vm-checks.log`; gimbal-nix
  `7256000` with gimbal-manager built from this tree, a VM-only input
  override, and a VM-only automatic login, both removed afterwards):
  - The page in a real Gimbal session opened by the bar tile's command,
    with QEMU's screen and a second screen added by Mango
    (`create_virtual_output`): both in the arrangement, named
    ("Red Hat, Inc. QEMU Monitor": a comma, so by connector), listed left
    to right; the bar's last tile is the Displays button.
  - Test, apply and save through the same client: Virtual-1 to 1920 × 1080
    at 125 %, the second screen moved; `monitors.conf` rewritten with the
    old header kept and a `.bak`; Mango's reload changed nothing. **After
    a reboot and a fresh login, Virtual-1 came back at 1920 × 1080,
    125 %.**
  - Mirroring: `gimbal-mirror` active, wl-mirror full screen on the second
    screen, focus back on the first; off: wl-mirror gone, the service
    stopped cleanly (`Result=success`, after `7256000`).
  - The VM is back on its normal config (`m2-logs/deploy-normal.log`).
- **Not checked by hand:** QEMU's second head stays unconnected with one
  VNC view (two views crash QEMU's EGL), and the VM has no way to click in
  the session, so dragging, Apply's question and Identify were checked by
  the UI tests (a real drag also on Broadway), not in the VM session. The
  VM's own `monitors.conf` keeps the test layout (Virtual-1 at 125 %; the
  old file is `monitors.conf.bak`). The keyring prompt
  in the VM screenshots comes from the VM-only automatic login (no
  password at login, so the keyring stays locked), not from the page.

## Release

Released as v0.11.0 (`87d0363`, Kyle: "Release 0.11.0") with gimbal-nix main = stable = `ff35c13` (the bar tile, the mirror service and the input bump); deployed to the build VM (`m2-logs/deploy-ff35c13.log`: gimbal-manager-0.11.0, both app-menu entries, the mirror unit, gimbald's methods) and the package cache refreshed (`publish-cache-ff35c13.log`, signed narinfo checked).

## Real hardware (Kyle, on the laptop)

1. The built-in screen alone: change scale, Keep, reboot.
2. An external monitor plugged in: arrange it, set its resolution and
   refresh, Keep; unplug and plug again.
3. Mirror to it.
4. Identify.
5. Then DS13: whether Mango Displays can leave Gimbal OS, and what happens
   to the uncommitted `mango-displays-monitor-identity.patch` edit.
