# M41: apps from the Store are "most up to date" or "stable"

**Released Dec 13, 2026 as 0.51.0** (Kyle: "Release M41"): tag `v0.51.0`
at `1b38ab6` ("Release 0.51.0" on `a850b2c`, M41). check.sh on the release
commit: everything passed except the known search-scroll flake
(`searching_opens_the_page_at_the_setting`), which passed alone; the release
build and `cargo deny` then passed on the same commit. gimbal-nix
main=stable=`f921da6` (input bump, CHANGELOG 0.51.0 and "Gimbal OS
1eb0946." under 0.50.0, on M41 Part A `6597c05`); Kyle's system built with
`gimbal-manager-0.51.0` and the new search list (1,566 rolling versions);
cache gimbal-cache `2667b94` (14 paths, verified, with the new list). Brief:
`../gimbal-manager-prompts/M41-most-up-to-date-or-stable.md`. D19 in
`../gimbal-nix-prompts/GIMBAL-OS-ARCHITECTURE.md`: apps roll, the system
doesn't. gimbal-nix's side: `../gimbal-nix-prompts/M41-report.md`.

Every NixOS app the Store or `gimbal install` puts in, and every recipe
whose NixOS module takes a package, now comes in one of two versions:

| The UI says | `apps.json` | Comes from |
| --- | --- | --- |
| **Most up to date** | `"channel": "latest"` | NixOS's own builds of the rolling branch (gimbal-nix's `nixpkgs-unstable`) |
| **Stable** | `"channel": "stable"`, or no field | Gimbal OS's nixpkgs (26.11) |

The person's default ("When you install an app": **I want the most up to
date** out of the box, or **I prefer stable releases**) is in
`~/.config/gimbal-manager/settings.json`; each app keeps its own in
`apps.json`, the same for everyone on the computer. Apps installed before
M41 have no field, so they stay stable until the Library's card switches
them. The UI never says "unstable" or "rolling" (a UI test checks the card,
the row and a Library subtitle).

## What changed

- **gm-core `versions`** (no I/O): `Settings` (`installVersions`, the
  card's `notNow`; missing, broken, newer or an unknown value read as "most
  up to date" with a log line); Nix's `compareVersions` (`newer`: the
  rolling branch can be behind a 26.11 backport, as Mullvad Browser 16.0.4
  against 16.0.3 is today); `versions_for` (both versions from the index,
  then the package list; none for R, D18, or for recipes without a
  package); the app page's `offer`; `library_note` (a row names its track
  only when it differs from the default); the card (`card_list`: only
  apps with no track whose rolling version is newer; `card_shows`: "Not
  now" hides it until an app not in that list appears); the held file and
  its notice; `failed_names`/`culprits`: the derivations a failed build
  names ("builder for" and "dependencies of derivation", so a failed
  source fetch or library still points at its app) matched to the latest
  apps' package names (`orca-slicer-2.5.3` is OrcaSlicer's,
  `orca-slicer-data-1` isn't); `rolling_rev` (the installed lock's
  `gimbal` → `nixpkgs-unstable`).
- **gm-core `apps`**: `Channel` (`latest` | `stable`, absent = stable) on
  `NixApp` and `RecipeApp`; `set_channel`, `channel_of`. `nixindex`:
  `latestVersion`, `pname`, recipes' `package`/`version`/`latestVersion`,
  `noChoice`. `packages`: `latestRev`, `latest` and `latest_version`.
  `terminal`: `--latest`/`--stable` (both: "Choose one"), the version line,
  `gimbal list`'s track ("NixOS 2.5.3, most up to date"; `"track"` in the
  JSON). `settings_search`: "stable", "up to date", "versions" find **When
  you install an app** (the Library tab).
- **gimbald**: `InstallNixpkgs(attr, instead_of, channel)`,
  `InstallRecipe(id, instead_of, channel)`, `InstallMany(a(sss) …)` (kind,
  id, channel); an empty channel (an older caller) is stable. The version
  recorded is the chosen track's. A recipe takes the channel only when
  it's first set up and has a package. New **`SetChannels(a(ss) apps, b
  apply)`**: installed apps' tracks; with `apply` a rebuild, undone on
  failure (the app page's switch); without, `apps.json` only and the next
  Update now installs them (the card). Things with no choice or not
  installed are refused.
- **gimbald `held.rs`** (decision 5): when Update now's rebuild fails and
  the failure is in a most-up-to-date app's chain, that app goes into
  `/etc/nixos/apps-held.json` at the rolling revision of the installed
  system's `flake.lock` (or its earlier hold), with the log line, its name
  and the version it keeps; the rebuild is tried again, as many times as
  new culprits turn up. Anything else stays a failure and everything is
  put back (the held file too). Each held app is tried once without its
  hold whenever the rolling revision moved; once it builds, it leaves the
  file. Switching an app to stable drops its hold. The nightly prepare does
  the same in its copy of the configuration (never `/etc/nixos`) and
  records the holds in `prepared/state.json` (`held`); Update now starts
  from them for the same Gimbal OS commit, so it doesn't repeat the failed
  build. The job's message says "OrcaSlicer stays at 2.5.3 this week: the
  newer version didn't build".
- **gm-system**: `install_nixpkgs`/`install_recipe` take the channel,
  `set_channels`, `install_many` takes (kind, id, channel). `versions`:
  `settings.json` read and written whole, the held file. `terminal`:
  `gimbal install` uses `--latest`/`--stable` or the person's default,
  says "Version: Most up to date · 1.19.0 (--stable for 1.18.0)" and asks
  about that version; `gimbal list` shows each NixOS app's and recipe's
  track.
- **gm-ui `versions_ui.rs`**: the Library's **When you install an app**
  row (a drop-down with Kyle's words and the line under it), the card
  (**N apps have newer versions. Use the most up to date versions?**, each
  "name stable → latest", **Switch them** / **Not now**), each row's track
  when it isn't the default, the held notice with **Details** (the log
  line). The index and package list come with search's index (read once,
  off the main thread). `app_page.rs`: not installed, the NixOS row shows
  both versions as a choice when they differ (the default ticked, the
  row's "Version …" follows the choice, the row opens by itself), or a
  small **Version** drop-down when they're the same; installed, its track
  ("Most up to date · 6.3.0") with **Switch to stable** / **Switch to most
  up to date**, and the held notice. The welcome's starter apps, Update
  all/Install flows (a .deb's or AppImage's "NixOS version instead",
  install commands, recipe offers, the sandbox's recipes) use the default
  without asking.

## Checks

- `scripts/check.sh`: fmt, clippy `-D warnings`, 893 tests on a private display (headless Mango), the release build and `cargo deny check`. The full run's one failure was the known search-scroll flake (`searching_opens_the_page_at_the_setting`, "scrolled past it"), which passed run alone; the release build and `cargo deny` were then run on their own and passed.
- gm-core: 9 new tests (the default for a missing, broken, newer and each
  value; Nix's version order; which kinds and recipes get the choice; the
  row for same and different versions; the card's list and Not now; the
  held notice and file; blaming a failed build; candidates' package names;
  the installed lock's rolling revision), plus terminal parsing and
  `gimbal list` lines, and the settings search entry.
- gimbald session tests on the test gimbald (`--test-session`, a private
  bus): `installs_record_the_chosen_version_and_switches_change_it`
  (latest, stable, R gets none, a recipe with and without a package,
  SetChannels with and without a rebuild, refusals, a failed switch put
  back); `a_latest_app_that_doesnt_build_is_held_the_rest_update_and_the_next_update_clears_it`
  (the fake rebuild fails OrcaSlicer as most up to date: the update
  succeeds, the lock moves, only OrcaSlicer is held at the installed
  rolling revision with its log line, two rebuilds; next week it builds
  and leaves the file; held again, an update with an unmoved rolling
  revision builds once; switching to stable drops it);
  `a_failure_that_isnt_a_latest_apps_stays_a_failure`;
  `the_prepare_holds_a_latest_app_and_update_now_starts_from_it` (the
  prepare's copy holds it, `/etc/nixos` untouched, Update now builds once).
  The terminal test: `gimbal install` with the default, `--stable`,
  `--latest` over "I prefer stable releases", and `gimbal list` / `--json`.
- UI tests on a private display (headless Mango; `headless.sh:` said
  private, `pgrep -x gtk4-broadwayd` empty):
  `installing_offers_both_versions_and_an_installed_app_switches`,
  `the_library_has_the_default_row_the_card_and_the_held_notice`,
  `searching_stable_finds_the_version_row_in_the_library`.
- Live look on a private Broadway display (`GIMBAL_MANAGER_FAKE_APPS` with a
  copy of Kyle's `/etc/nixos/apps.json` and the new index files, nothing
  installed): the Library showed **When you install an app** on "I want
  the most up to date" and the card "4 apps have newer versions" with
  Discord 1.0.168 → 1.0.171, jetbrains-toolbox 3.9.1.89198 → 3.9.2.89815,
  OpenCode 2.3.0 → 2.4.4, orca-slicer 2.4.2 → 2.5.3; Brave Origin's row
  said "· Stable" and its page "Stable · 1.100.62" with **Switch to most up
  to date**; Zed's page (not installed) opened with "Most up to date ·
  1.31.0" ticked and "Stable · 1.30.2", and picking Stable changed the row
  to "Version 1.30.2". Found and fixed there: the row didn't open by
  itself (the page's remembered-open state won); now it opens the first
  time. Seen, not changed: the drop-down shows "I want the most …" cut
  short in an 800-pixel-wide window; Kyle's searched apps are named by
  their package (orca-slicer) in the card, as on their Library rows; an
  installed app's row says the version recorded at install (Brave Origin
  1.100.59) while its track line says the current one (1.100.62).

## What Kyle checks after release

1. Library: **When you install an app** says **I want the most up to date**.
2. The card lists the apps with newer versions (on Dec 13's lock:
   Discord, JetBrains Toolbox, OpenCode, OrcaSlicer; ProtonPlus has caught
   up). **Switch them** (password), then **Update now**: each opens at its
   new version.
3. Install one new app with each choice on its page; `gimbal list` shows
   the tracks. `gimbal install uv --stable` says "Version: Stable · …".
4. An app page of an installed NixOS app shows its track and the switch.

Not tried for real: a real held app (it needs a rolling app that fails on
a real update; the test gimbald covers the logic, and gimbal-nix's
`apps-channels` check builds a held app's evaluation from a real older
revision).

## What's new (for gimbal-nix's CHANGELOG at release)

- **Apps from the Store can be the most up-to-date version or the stable
  one.** The Library's **When you install an app** says which you get by
  default: **I want the most up to date** (new versions within a week or
  so) or **I prefer stable releases** (only fixes until Gimbal OS's next
  big update). An app's page lets you pick for that app, and switch later.
- **Apps you already have stay as they are.** If newer versions are out,
  the Library offers to switch them in one go.
- **An app whose newer version doesn't build keeps the version it has**
  for the week, and the Library says so. The rest of the update goes on.
- In a terminal: `gimbal install NAME --latest` or `--stable`;
  `gimbal list` shows which each app follows.
