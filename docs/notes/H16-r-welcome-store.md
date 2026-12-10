# HANDOFF-16 Phase 4: R and RStudio in the welcome and the Store

Built Dec 10, 2026 (Kyle: "let's actually build Phase 4 first"). The brief is
`../gimbal-nix-prompts/HANDOFF-16-r-environment.md`, Phase 4; Phases 1-2
(Gimbal's R, the R recipe and the install bridge) are gimbal-nix `58657c1`
and `9aa3652`. Local commit only; Kyle pushes. Not released: no version
bump (0.42.0 stays until "Release").

## What changed

- **R is the R recipe** (`starter_apps.rs`): `Recipe("r")` instead of
  `Nixpkgs("R")`, "R for statistics, set up so installing packages works
  as on any computer." RStudio: "An editor for R. Ticking it sets up R too."
- **RStudio needs R** (decision 10): `starter_apps::needs("rstudio") ==
  ["r"]`, `needed_by`, and `with_needs(ids, installed)` (adds R unless
  it's installed already, in the list's order, so R comes first).
- **The welcome** (`welcome.rs`):
  - ticking RStudio ticks R; R then can't be unticked and says "… · RStudio
    needs it"; unticking RStudio frees it (it stays ticked);
  - before the installs, when R is among them, it asks **"Where will your R
    projects be?"** (`~/R-projects` filled in, Choose… for a folder picker,
    any folder or a new one). `~/R` and folders in it are refused with a
    reason, since that's R's package library. "Leave R out" unticks R and
    RStudio and installs the rest;
  - R's recipe and RStudio's `.deb` go to gimbald in the same InstallMany
    (one password, one rebuild), R first;
  - then, as the person, `gimbal-r setup --projects DIR`
    (`/run/current-system/sw/bin/gimbal-r`): the row says "Setting up",
    then "Installed". If the setup stops, the row says "Installed, but its
    setup stopped: … To try again, run gimbal-r setup in a terminal." and R
    still counts as installed.
- **The Store** (`apps_page.rs`, `r_setup_ui.rs`): RStudio there opens the
  welcome's list with it ticked (0.39.2), so all of the above applies.
  Anything else that installs the R recipe (R's page in the Store,
  switching NixOS's R to Gimbal's, an install command's recipe pick) is
  followed by "R is installed. Where will your R projects be?" and the same
  setup, said in a toast ("R is set up. Your R projects are in
  ~/R-projects.") or a dialog if it stops. "Not now" says how to do it
  later. The recipe's own toast is "R is installed." (not "set up").
- **gm-core `r_setup.rs`**: the folder rules (`resolve`, `shown`), the
  command and its arguments, the failure line. No I/O.

## Checks

- `scripts/check.sh` passes (fmt, clippy `-D warnings`, every test on a
  private headless Mango: gm-ui 204, the release build, `cargo deny`).
- New tests: gm-core `r_setup` (4) and
  `starter_apps::rstudio_brings_r_and_r_installs_first`; gm-ui
  `ticking_rstudio_ticks_r_and_keeps_it_ticked`,
  `r_asks_for_its_projects_folder_then_installs_with_rstudio_and_sets_up`
  (`~/R` refused, then a folder with a space; one InstallMany with
  `recipe:r` and the `.deb`; `gimbal-r setup --projects …` recorded),
  `leaving_r_out_leaves_rstudio_out_and_installs_the_rest`,
  `rs_setup_failing_says_so_but_r_counts_as_installed`,
  `rstudio_alone_when_r_is_set_up_already` (no question, no R),
  `the_store_s_r_recipe_asks_for_the_folder_after_it_installs` (Use, then
  Not now).
- Live, the release build on a private Broadway display with the fake
  sources and a scratch HOME (`gimbal-nix-prompts/handoff-16-logs/
  phase4-r-question.jpg`): the Store's RStudio action opened the list with
  RStudio ticked and "Install 2 apps"; Install asked "Where will your R
  projects be?" (`~/R-projects`, Choose…, Use this folder, Leave R out);
  Use this folder → one `install-many recipe:r files 1`, then `setup
  --projects <home>/R-projects`, "2 apps installed". Broadway aborted once
  (its known `broadway-output.c:458` assertion) and was restarted. The
  question shows over the tour, which the welcome had already moved to (as
  with Sunshine's sign-in).

## For Kyle

- On his desktop the welcome's R row is no longer "Installed" (his R is
  NixOS's plain R, a package). Ticking R installs the recipe; gimbal-nix
  then leaves the plain R out (apps.nix, Phase 1). His RStudio already
  uses Gimbal's R after the next gimbal-nix update.
- Hand checks: the folder picker (Choose…) in the real session; the
  welcome at login with R and RStudio ticked; that RStudio opens in the
  chosen folder afterwards.

## Released Dec 10, 2026 as 0.43.0

Kyle: "You can Release R." Tag `v0.43.0` at `62f8e3e` ("Release 0.43.0",
check.sh passed on it: UI 204). gimbal-nix main = stable = `7404ea0`
(input bump; CHANGELOG "R that just works, and Gimbal Manager 0.43.0", and
"Gimbal OS 6045444." under 0.42.0), shipping gimbal-nix's HANDOFF-16
commits 58657c1..fd7a418 with it. Kyle's whole system built from it
(gimbal-manager-0.43.0; RStudio → Gimbal's R). Package cache gimbal-cache
`d15d23b`: 14 paths (the 9 apps plus Gimbal's R, its pak, index, name list
and tools), `nix store verify` passed. Hermes (M36, briefed as 0.43.0) moves
to 0.44.0.

After `gimbal update`: RStudio runs Gimbal's R at once. To switch from
NixOS's plain R, tick R in Welcome & tour (Settings → About) or install R's
recipe in the Store; then pick the projects folder.
