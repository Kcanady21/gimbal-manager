# HANDOFF-17 Phase 2: Project Maya's drive question (Dec 10, 2026)

Brief: `gimbal-nix-prompts/HANDOFF-17-project-maya.md`. Needs gimbal-nix
`09ee713` (the `maya` recipe and `gimbal-maya`). Built locally, not
released, no version bump.

## What it does

- **Welcome:** "Project Maya" in the AI group ("Runs big AI models on your
  own AMD graphics cards."), a recipe like Ollama. Ticking it and pressing
  Install asks **"Where should Maya keep its models?"** before anything
  installs (Leave Maya out drops only Maya). After the rebuild,
  `gimbal-maya check --models DIR` then `gimbal-maya setup --models DIR`,
  which opens Maya's own setup in a terminal. The row says
  "Installed · its setup is open in a terminal window"; a folder
  gimbal-maya refuses gives "Installed, but its setup stopped: <reason> To
  try again, run gimbal-maya setup in a terminal." (counted as installed).
- **Store / any other way the recipe goes in:** the same question after it's
  in ("Project Maya is installed. Where should …"), Not now says how to do
  it later.
- **App page:** an installed Maya has **Move models…**: the question again
  ("Move Maya's models? They're in … now."), then `gimbal-maya move`
  (stops Maya, moves or copies and checks, rewrites Maya's configs). Open
  starts Maya and opens its dashboard (`maya.desktop` = `gimbal-maya open`).
- **The question:** one row per mounted drive, from `lsblk -J -b`
  (gm-system `maya::drives`): name (label and model), "Fastest · NVMe" /
  "NVMe" / "SSD" / "USB drive, not recommended" / "Hard disk, too slow for
  Maya", "This computer's main drive", free space. Hard disks, read-only
  drives, drives you can't write to and drives under 100 GB free are greyed
  out with the reason. "Fastest" = the NVMe with the fastest PCIe link
  (sysfs `current_link_speed` × width), only when the links differ. Below:
  the folder (`<drive>/Maya-models`, `~/Maya-models` on the system drive),
  editable, with **Choose another folder…**; a typed folder is checked
  against its drive, and network folders are refused (statfs).
- **First offer:** the folder gimbal-maya saved before; else the roomiest
  NVMe that isn't the system drive; else the system drive; else any usable
  one. On Kyle's desktop that's `/mnt/Nvme-Storage-1/Maya-models`; he picks
  the 990 EVO (`~/Maya-models`), one click.
- D16: Maya is a third-party app like Ollama and OpenCode, so it's listed
  with AI off too; the AI-off tests allow "AI models" in the AI group's
  lines and still pass.

## Code

- `crates/gm-core/src/maya_setup.rs`: lsblk parsing, link speeds, rows,
  problems, preselection, folder rules, gimbal-maya's arguments (9 tests,
  Kyle's real drives as a fixture).
- `crates/gm-system/src/maya.rs`: lsblk + sysfs + access(2), folder facts by
  statfs/statvfs (cheap enough per keystroke), the saved folder (2 tests).
- `crates/gm-ui/src/maya_setup_ui.rs`: the dialog, the welcome/Store/app
  page flows. Wired in `welcome.rs` (new state `SetupOpen`),
  `apps_page.rs`, `app_page.rs`; starter app in `starter_apps.rs`.
- UI tests (5): `maya_asks_which_drive_then_installs_and_opens_its_setup`,
  `leaving_maya_out_installs_the_rest`,
  `a_folder_gimbal_maya_refuses_says_why_and_maya_counts_as_installed`,
  `the_store_s_maya_recipe_asks_for_the_drive_after_it_installs`,
  `mayas_app_page_moves_its_models_to_another_drive`.

## Verified

- `scripts/check.sh` passes: fmt, clippy `-D warnings`, 741 tests (UI 209 on
  a private headless Mango), the release build, `cargo deny check`.
- Live, the release build on a private Broadway display (`:7`) with the fake
  apps source, a scratch HOME and **this desktop's real `lsblk` output**
  (`gimbal-nix-prompts/handoff-17-logs/phase2-drive-question.jpg`): the
  Library's Project Maya page shows Move models…; the question listed all six
  drives with their kind and free space, the saved folder
  (`/mnt/Nvme-Storage-1/Maya-models`) ticked; choosing the 990 EVO row put
  `~/Maya-models` in the folder box; Move here recorded `move --models
  <home>/Maya-models` and said "Maya's models are now in ~/Maya-models."
  Fixed from that look: the folder box was squeezed by the button (now the
  button sits under it). Broadway aborted once (its known
  `broadway-output.c:458`) and once kept the radio dot on the old row while
  the folder box showed the new choice (stale repaint; the tests check the
  radios). The welcome's list couldn't be scrolled to the AI group through
  Broadway (no keyboard, slow wheel): that flow is covered by the UI tests.
- Fake mode has no link speeds, so "Fastest" didn't show there; the real
  path reads sysfs (unit-tested with Kyle's three NVMe links: 990 EVO 7.9
  GB/s, NVME 3 3.9 GB/s, Nvme-Storage-1 2.0 GB/s).

## For Kyle (hand checks)

- After `gimbal update` with this Manager and gimbal-nix: tick Project Maya
  in Welcome & tour (or the Store), pick the 990 EVO row, Install. The
  rebuild, then a Ghostty window with Maya's own questions (model, GPUs,
  context; the download needs your y).
- **Reboot first**: the chipset 7900 XT fell off the bus at 14:47 Dec 10, and
  ROCm can't start on any card until it's back.
- Move models… to `/mnt/Nvme-Storage-1/Maya-models` and back (Maya stopped
  and started around it).

## Released Dec 10, 2026 as 0.44.0

Kyle: "Release Zen and Project Maya." Tag `v0.44.0` at `f5da58e` ("Release
0.44.0", check.sh passed on it: UI 209, private headless Mango). gimbal-nix
main = stable = `c146597` (input bump; CHANGELOG "Project Maya, Zen 1.26b
and Gimbal Manager 0.44.0", and "Gimbal OS 2816091." under the Claude
Desktop section), shipping the HANDOFF-17 gimbal-nix commits (783c79b,
c54e8db, rebased from 09ee713/09e3507) and Zen 1.26b (caa0a97). Kyle's whole
system built from it (gimbal-manager-0.44.0). Package cache gimbal-cache
`1fab8f2`: 14 paths, `nix store verify` passed. Hermes (M36) moves to
0.45.0. The GPU run is still not verified: it needs the reboot above.
