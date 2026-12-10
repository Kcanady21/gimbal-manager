# M35: exit nodes by region and country, from Settings or the top bar

Built by Claude, Dec 10, 2026. Kyle: "Build M35" (option A for the bar,
"Yes, nearest city" for the fallback). The brief is
`../gimbal-manager-prompts/M35-exit-node-picker.md`. Screenshots and the real
timing results are in `../gimbal-nix-prompts/m35-logs/`.

Version: released as **Gimbal Manager 0.41.0** (Kyle: "Double check which
version we're on then go ahead and release"). It was built as 0.42.0, the
brief's number, because 0.41.0 was planned for M34; M34 was never built,
0.40.5 was the last release, so M35 takes 0.41.0 and M34 moves to 0.42.0.
The first commit's title still says 0.42.0.

**RELEASED Dec 10** (Kyle: "go ahead and release"): tag `v0.41.0` at
`425e001` (check.sh passed on it); gimbal-nix main=stable=`3f81ae2` (with
the tile commits `1d30b86` and `88be8eb`; input bump, CHANGELOG 0.41.0 and
"Gimbal OS 16464e2." under Gimbal Files 0.3.3). Kyle's whole system built
(`gimbal-manager-0.41.0` = `0d8py7rg…`). Package cache refreshed:
gimbal-cache `b8e37d9`, 9 paths, `nix store verify` passed with
gimbal-cache-2 (after Pages deployed; Nix's negative-lookup cache needed
`--option narinfo-cache-negative-ttl 0`). Commits, both LOCAL: gimbal-manager (this one) and gimbal-nix
`1d30b86` (the tile). gimbal-nix still pins Manager v0.40.5: the input bump
and the CHANGELOG line come with the release.

## What was built

**Added the same day, before release (Kyle: "Because the US is so large and
so dense it should probably have a state breakdown instead of just clicking
USA and autoconnecting", then "Yes, build it"):** the USA opens its states.
Mullvad's 20 US cities are in 16 states plus DC (Texas 3, California 2);
no other country has more than 5 cities or names a state. See EN1b.

### Manager

- **EN1** `gm-core/src/exit_nodes.rs` (new): `Region` (North America,
  Central & South America, Europe, Middle East, Africa, Asia, Oceania,
  Other), `region(code)`, `by_region(status)` → region → country → city.
  All 49 of Mullvad's countries have a region (test, and Kyle's real list:
  NA 3, C&S America 5, Europe 28, Middle East 2, Africa 2, Asia 7,
  Oceania 2, none under Other). `tailscale::Location` gained `latitude` and
  `longitude`.
- **EN1b** states (only where every city names one: the USA). gm-core
  `state_of("Miami, FL")` → "FL" ("Washington DC" → "DC"), `state_name`
  (50 states + DC), `Country::states()` → each state as its own area with
  the code "US-FL" and the name "Florida", so the pick, the cache and the
  command work on a state as on a country (`country(s, "US-FL")`,
  `gimbal-manager --exit-node fastest US-FL`). `list` gives the USA a
  `states` array. `city_matches` lets the search find a state by name or
  code ("texas", "TX").
- **EN2** the pick, split in two:
  - gm-core decides: `candidates` (online only; **one per city first, then
    a second per city while there's room**, biggest cities first in each
    round, at most 24); `endpoints(netmap)` reads public IPv4 addresses
    **only for WireGuard-only peers** (Mullvad's), never the person's own
    devices; `ping_average`; `fastest` (ties within 2 ms go to Tailscale's
    Priority); `suggested` + `place_of` + `distance_km` + `nearest` (the
    nearest-city fallback); `ranked` (the last fallback); `decide`;
    `pick_words`; the 10-minute cache (timed picks only, server and time,
    never a place).
  - gm-system runs the programs, blocking (`gm-system/src/exit_nodes.rs`,
    new): `ping -n -q -c 3 -i 0.2 -W 1`, 12 at a time on scoped threads;
    `tailscale debug netmap`, `exit-node suggest` (asked only when nothing
    answered), `set`; the cache at `~/.cache/gimbal-manager/exit-nodes.json`.
    `Tools` names the programs so the tests use stand-ins.
- **EN3** the Exit node list (`network_page.rs` `fill_exits`): None, Your
  devices, then one group per region. A country row picks its fastest
  server (a spinner and "Finding the fastest server…" while it runs; the
  list closes when it's set). Its "Choose a city" button (a toggle) shows
  the cities under it, each with its best server as before. The country in
  use is ticked, with "In use: <city>". Search shows matching cities
  directly. A failure shows in red at the top of the list. **The USA** row
  shows "N states" and only opens or closes its states (never connects):
  "Fastest anywhere in the USA" first, then each state (a click = its
  fastest server; "Choose a city" only where a state or country has more
  than one city, e.g. Texas). The Exit node
  row then says e.g. "Mullvad: Atlanta, GA, USA · 12 ms", or "(couldn't
  time the servers; used the nearest city)" / "(… used Tailscale's
  ranking)".
- **EN4** "Show on the top bar" (`net-ts-bar`), under Exit node. Shown when
  Tailscale is connected and `noctalia msg config-get plugins.enabled`
  answers. On: `noctalia msg plugins enable kyle/gimbal-exit-node`, then
  `config-set bar.main.end` with `exit-node` after `network` (unless a
  lane already has it). Off: out of every `bar.main` lane that has it, then
  `plugins disable`. The state is read back from Noctalia when the page is
  shown and after each change, never kept by Manager. Errors: "The top bar
  didn't take the change. <Noctalia's line>".
- **EN5** `gimbal-manager --exit-node status | list | fastest <CC> | off |
  set <ip>` (`gm-ui/src/exit_node_cmd.rs`, handled in `main()` before the
  application: no window, no display, no D-Bus); `--exit-nodes` opens
  Settings → Network with the list open (as a flag, and as an action for a
  running Manager).
- **EN6** Settings search: Exit node gained "vpn mullvad country region
  fastest server"; "Show on the top bar" is its own entry.

### The tile (gimbal-nix `1d30b86`)

- `desktop/noctalia/plugins/gimbal-exit-node/`: `widget.luau` asks
  `gimbal-manager --exit-node status` every 5 s; hidden unless `running`;
  glyph `globe` with an exit node, `globe-off` without; tooltip = `words`.
  Left click: the panel. Right click: `gimbal-manager --exit-nodes`.
  `panel.luau`: what's in use, Turn off, your devices, regions folded but
  the one in use, a button per country (`--exit-node fastest <code>`); the
  USA's button opens "USA by state" with "Fastest anywhere in the USA" and
  a button per state (`fastest US-FL`); the result line, "More choices…". Codes and addresses are checked before
  they reach the shell.
- `gimbal.toml`: `[widget.exit-node] type = "kyle/gimbal-exit-node:btn"`,
  not in a lane or `[plugins] enabled` (the switch adds it).

## After the release: the tile's icons (gimbal-nix `e008d91`, Dec 10)

Kyle: "Why can't I change what glyph it uses in the Noctalia settings? I
want to use the ghost", then "add and release them such that when it's on
it has a color and when it's off it's gray". The tile had no settings. It
now declares two `[[widget.setting]]` of type `glyph` (`glyph_on`, default
`globe`; `glyph_off`, default `globe-off`), read with `noctalia.getConfig`
on every update, and calls `barWidget.setGlyphColor("primary")` while an
exit node is on, `"on_surface_variant"` while it's off. On a test Noctalia:
default on (accent globe), default off (grey crossed-out globe), then
`noctalia msg config-set widget.exit-node.glyph_on '"ghost"'` (the value
must be quoted TOML) and `glyph_off '"ghost-off"'`: the ghost in accent and
grey within 5 s (`m35-logs/tile-icons-default-and-ghost.png`). Lint clean.
Kyle's system built; the cache's paths didn't change (b8e37d9 still
covers e008d91). Not seen: picking the icon in Noctalia's settings window
itself.

## Changes from the brief

- Candidates go one per city first, then a second: "biggest cities first"
  alone would have left out the USA's small cities (Miami among them) when
  there are more than 12.
- Glyphs `globe` / `globe-off`: Noctalia 5.6's Tabler set has no `world`
  or `world-off` (it drew a fallback globe for both).
- JSON in Luau is `noctalia.json.decode` (no `json` global; Wallhaven uses
  the same).
- The plugin's `dependencies` are `["gimbal-manager"]` only: the tile runs
  nothing else.
- The panel is 500 px wide (the brief didn't say; at 440 "Massachusetts"
  was cut off in the state grid).
- gm-system's `run()` retries for up to half a second when starting a
  program fails with "text file busy". The tests write stand-in scripts
  while other tests start processes, and Linux refuses to run a file that a
  just-forked process still has open for writing; it failed
  `the_tile_goes_on_and_off_the_bar` once in a full run.
- The UI test's stand-in for the switch records "on"/"off"; the exact
  `noctalia msg` commands are tested in gm-system against a stand-in
  `noctalia` (`the_tile_goes_on_and_off_the_bar`).

## Step 0 (scratch Noctalia 5.6.0 on a private headless Mango)

A scratch `XDG_RUNTIME_DIR` (`/tmp/gimbal-m35/run`), so `noctalia msg` could
only reach the scratch instance (its socket is
`$XDG_RUNTIME_DIR/noctalia-<WAYLAND_DISPLAY>.sock`), scratch `XDG_*`, a
scratch session bus. A scratch `settings.toml` with its own `[plugins]
enabled`, as Kyle's has.

1. `noctalia msg plugins enable kyle/gimbal-exit-node` → "ok", saved in the
   scratch `settings.toml` `[plugins] enabled`.
2. `config-set bar.main.end "['tray', …, 'network', 'exit-node', …]"` →
   "ok", saved as `[bar.main] end = [...]`; the tile appeared without a
   restart and was still there after Noctalia restarted.
3. `exit-node` alone in a lane → "widget factory: unknown widget
   \"exit-node\"". With `[widget.exit-node] type = "kyle/gimbal-exit-node:btn"`
   it works (so does naming `kyle/gimbal-exit-node:btn` in the lane).
4. `noctalia plugins lint` on the plugin: 0 errors, 0 warnings.

Also: `NOCTALIA_CONFIG_HOME`/`NOCTALIA_STATE_HOME` are base folders
(Noctalia adds `noctalia/`); plain `XDG_*` was enough.

## Checks

- `scripts/check.sh`: passes (fmt, clippy, tests on a private headless
  Mango, release build, deny; after the states: gimbald 61, gm-core 377,
  gm-system 57, UI 193). Two runs on the way failed in tests M35 doesn't
  touch, both passing alone and in the next full run: Settings search's
  "scrolled past it" (Appearance, corner roundness) and gimbald's
  `a_gimbald_that_dies_mid_job_is_reported_not_waited_for` (its process
  list read empty; the scratch Noctalia was starting at the time). New
  tests: gm-core 13 (`exit_nodes::tests`, with `the_usa_by_state`),
  gm-system 4 (`exit_nodes::tests`, stand-in `tailscale`, `ping`,
  `noctalia`), UI 2 (`exit_nodes_by_region_the_fastest_and_the_bar`,
  `the_bar_tile_opens_the_exit_node_list`), the command 2
  (`gm-ui/tests/exit_node_cmd.rs`: the built binary with no display, no bus,
  stand-ins on PATH). The M10 exit-node test was updated (country rows are
  named by code now).
- gimbal-nix: Kyle's whole system built from `1d30b86` without switching
  (`nixos-system-kyle-desktop-…` `wm3szn3q…`); its home-manager
  `gimbal.toml` has `[widget.exit-node]` and the plugin folder has
  `gimbal-exit-node`.
- **Real timing, read only** (the real `ping` to Mullvad's servers, the real
  status and netmap served by a stand-in `tailscale` that kept `set` to
  itself; Kyle's Tailscale was never changed, `ExitNodeID` still empty
  after): USA → Miami `us-mia-wg-002` 23 ms in 1.15 s; Sweden → Malmö 128
  ms in 0.68 s; Australia → Sydney 245 ms in 0.84 s.
- **The tile's poll**: the release build's `--exit-node status` takes
  0.03–0.05 s and about 31 MB while it runs; against Kyle's real
  Tailscale (read only) it answered `{"running":true,"current":null,
  "lan_access":false,"words":"Exit node: off"}`.
- **Live, scratch Noctalia + the built Manager** (stand-in `tailscale` and
  `ping` first on PATH, the scratch bus): the tile hidden/shown, `globe-off`
  then `globe` after `--exit-node fastest US` (`tile-off-on.png`); the
  panel opened with `noctalia msg panel-open` (`tile-panel.png`): the
  heading "Exit node: Ashburn, VA, USA · 9 ms", Turn off, North America
  open with USA highlighted, the other regions folded, More choices….
  After the states: `fastest US-TX` through the stand-ins → Dallas, and
  the panel opened on "USA by state" by itself (the country in use) with
  "Fastest anywhere in the USA" and the state grid
  (`tile-panel-usa-states.png`). Kyle's real list (read only): only the
  USA has states, 17 (Texas 3 cities, California 2, the rest 1).
  `gimbal-manager --exit-nodes` opened Settings → Network with the list
  (`manager-exit-nodes*.png`). That run found a bug, fixed: group titles
  are markup, so "Central & South America" was blank (now escaped).

## Not seen (Kyle's hand test)

- The Manager list's USA rows on screen (tested in the UI test, not seen:
  opening them needs a click).
- Clicking in the tile's panel (a headless Mango has no input): a country,
  the USA's states,
  Turn off, a device, More choices…, right click.
- The switch against Kyle's real Noctalia: it adds `exit-node` to his
  `bar.main.end` in `~/.local/state/noctalia/settings.toml` (through
  Noctalia). For someone whose `end` was still Gimbal's default, that lane
  becomes their own from then on, so later Gimbal changes to `end` won't
  reach them (true of any change they make in Noctalia's bar settings).
- A real exit node set from the list or the tile, and how the times look
  while one is already on (each includes the extra step through it).
