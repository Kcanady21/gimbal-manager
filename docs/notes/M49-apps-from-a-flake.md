# M49: install apps from a project's own flake

Brief: `gimbal-manager-prompts/M49-apps-from-a-flake.md`. Built Dec 18, 2026
by Claude (Kyle: "Build M48 then M49"), on top of M48 (`f2ca3ba`).
gimbal-nix: `be1d319` (on top of M48's `4e6afb4`). Kyle's four choices
weren't answered, so the brief's defaults are used:
1. Radicle ids are read through iris.radicle.network's git HTTPS, and the
   review says Radicle's signature check isn't done.
2. A flake's own settings (`nixConfig`) are never used.
3. Apps are installed for everyone on the computer.
4. Update automatically is on.

## What changed

**gm-core**
- `flake.rs` (new):
  - `recognise`: `nix run|shell|build|profile install|add <ref>`, a bare
    `github:`/`gitlab:`/`sourcehut:`/`git+https://` reference, a repo link,
    `git clone <link>`, `rad clone … rad:z…`, or a bare `rad:` id. The
    last four count only if the repo has a `flake.nix` (`sure` false).
    Local paths, SSH, plain HTTP, `?rev=` and `.#x` are refused.
  - `url_ok`, `rev_ok`, `nar_hash_ok`, `name_ok`, and `entry_problem`, the
    one field-by-field check gimbald and the test stand-in both use (and
    gimbal-nix repeats).
  - `locked(url, rev)`: `git+https://…?rev=R` or `github:o/r/R`. **Change
    from the brief:** Nix 2.35 refuses a `narHash` in a git URL ("Failed
    to fetch git repository …?narHash=…"). A commit id alone counts as
    locked for pure evaluation (checked: `getFlake` of the unlocked URL is
    refused, the `?rev=` one is accepted), and a git commit already pins
    the content. `narHash` is still recorded and checked as a field.
  - `with_ref`, `parse_metadata`, `packages` (`nix flake show --json`,
    `default` first; only `packages.<system>`), `pick`, `from_words`,
    `app_id`, `guess_name`. The name comes from the clone's folder, else
    the description before its colon ("PengVIn: the title…" → "PengVIn"),
    else the repo, else the package. Also `git_url` and `branches`.
- `apps.rs`: `FlakeApp { id, name, url, ref, rev, narHash, lastModified,
  attr, menu?, insteadOf }`, `FlakeMenu { name, program, args, icon }`, and
  `Apps::flakes` with `flake` / `upsert_flake` / `remove_flake`.
- `auto_update.rs`: `Staged::flakes`. `flake_newer` (same flake and
  package, another commit, later by commit time) is used by
  `still_newer`, `only` and `merge`. `merge` keeps the installed entry's
  name, menu and branch. `Switch::Flake` with its row text.
- `page.rs` / `search.rs` / `terminal.rs`: `Kind::Flake` (after NixOS and
  recipes, D13) and `Thing::Flake`. The app page's row says "From its
  project's own recipe", with the commit, where from and the branch.
  `Updates::flake`.

**gimbald**
- `InstallFlake(s entry)`: the entry as JSON, `entry_problem`, rebuild,
  rollback. Installing a newer commit by hand drops its staged update.
- `StageFlakes(s entries)` (polkit `stage-updates`): only later commits of
  installed flake apps go into `prepared/staged.json`. The prepare and
  Update now merge them with M40's `merge`, and pinned ones are left out.
- `Remove` handles flake apps.

**gm-system**
- `flake.rs` (new): `lock` (`nix flake metadata`, with `NoFlake` told
  apart), `has_nix_config` (reads the fetched `flake.nix`), `show`,
  `build` (`nix build --no-link --print-build-logs`, each line passed on,
  a `Cancellable` stops it), `sizes` (the closure, and the part the
  running system doesn't have), `programs`, `menu_entries`, `icons`.
  Every call passes `--option accept-flake-config false`.
- `Client::install_flake`, `Client::stage_flakes`.

**gm-ui**
- `flake_ui.rs` (new):
  - `offer` (from `check_command_for`, after known installers and
    recipes): it locks the flake first. A repo without a `flake.nix` goes
    on to the sandbox offer.
  - `show_choice` (A2): a NixOS package of the guessed name first when
    one exists, then **Build from the project's own recipe**, then **The
    project's installer, in a sandbox** when the command is a script.
  - `choose_package` when there's no default.
  - `start_build`: progress, time so far, Nix's log, Stop. Failure or Stop:
    "Nothing on your computer has changed.", with the log saved under
    `~/.local/state/gimbal-manager/flake/`.
  - `show_review` (C1, C2): "Built here in N min. Adds X", from where, the
    commit and its date, the branch, the description, programs, menu
    entries, "Written by the project's developers. NixOS hasn't checked
    it.", the Radicle line, and the `nixConfig` line when there is one. When
    the package has no menu entry: **Add to the app menu** (on), Name, and
    Runs (the program and its words, e.g. `pengvin` + `gui`).
  - `update` (D3) and `follow_branch` (D4: `git ls-remote --heads`, then
    that branch's newest commit), both built and reviewed the same way.
  - `check_result` (D1): up to date, a later commit, or "the project
    rewrote its history", which isn't offered automatically.
- The app page: **Update** when a check found a later commit, and
  **Follow branch…**. The Library lists flake apps with M45's switches,
  and per-app Check for update goes through `flake_ui::newest`.
- `weekly.rs` `stage_flakes` (D2): flake apps switched on are locked,
  built as the user when later, then handed to `StageFlakes`. Failures go
  in the week's record.

**gimbal-nix** (`be1d319`)
- `apps.nix`: `flakes` → `builtins.getFlake (locked)`'s
  `packages.<system>.<attr>`, plus a `makeDesktopItem` from `menu`. The
  same field checks; a bad entry fails evaluation with its id.
- `checks/apps-flakes` (`nix build .#checks.x86_64-linux.apps-flakes`):
  PengVIn at one commit on the system, its menu entry's `Exec=…/bin/pengvin
  gui`, and a `path:/etc` entry refused. **Change from the brief:** no test
  flake kept in the repo, because entries may only name web addresses, never
  `path:`. The check fetches PengVIn's flake at evaluation, as apps-pinned
  fetches package sets.
  - Found while building it: reading the menu entry's file forced Nix to
    build the entry, and with it PengVIn itself. The check now reads the
    entry's text from its derivation (`drvAttrs.text`) and builds nothing.

## Verified

- gm-core: 509 unit tests, including PengVIn's real `nix flake metadata`
  and `nix flake show` answers, the field checks (a menu word
  `gui; rm -rf ~`, a name with a newline, a `../bin/sh` program), and the
  merge of a staged commit.
- gm-system: path-info both shapes, Nix's reasons, programs and icons.
- gimbald session test: install, four refusals, stage (an earlier commit
  refused, a later one kept), install by hand drops the staged one, remove.
- UI tests (private headless Mango):
  - `pengvins_command_installs_from_its_own_flake`: PengVIn's command →
    choice (flake and script rows, no NixOS row, the Radicle line) → build
    → review (body, from, unchecked, Radicle, the menu on) → `gui` typed →
    installed entry with menu args `gui`, listed in the Library.
  - `a_repo_without_a_flake_goes_to_the_sandbox_offer`.
  - `a_flake_that_doesnt_build_changes_nothing` (the log saved; nothing
    installed).
  - `stop_stops_a_flake_build`. It found a real bug: closing the build
    dialog after the build ended sent its "stop" response, so a failed
    build said "You stopped …". Stop now counts only while it builds.
  - `a_flake_app_updates_by_commit_and_follows_a_branch` (check → "Update
    available: 0000000 → 9293224", update keeps the menu entry, follow
    `unstable`).
  - `a_rewritten_history_isnt_offered`.
- Real Nix on this desktop, as the user:
  - `nix flake metadata` and `nix flake show` of PengVIn through the seed.
  - `getFlake` of the locked URL in pure evaluation.
  - `checks.apps-flakes`.
  - PengVIn built at `9293224` → `/nix/store/k5s20sac…-pengvin-0.3.0`.
- **Live check in the real app** (debug build, real `nix` and the real
  seed, scratch `XDG_*` dirs, private bus) on a private headless Mango with
  M33's virtual pointer, using PengVIn's real command (`rad clone … &&
  ./PengVIn/install.sh`) as `--install-command`:
  1. The choice: "“PengVIn” has its own recipe", "From iris.radicle.network ·
     PengVIn. PengVIn: the title on Linux over patched RADV", the flake row
     (selected) and the sandbox row, and the Radicle line
     (`gimbal-manager-prompts/m49-logs/1-choice.png`).
  2. Continue: the app locked PengVIn's *newest* `main`, `786830e` (it had
     moved since the morning's `9293224`), and built it as the user with
     live progress, the time so far and Stop (`2-building.png`). The real
     build took about 2 minutes.
  3. The review: "Built here in 2 min. Adds 2.1 GB (3.3 GB with what it
     shares with the system).", from iris.radicle.network · PengVIn, commit
     786830e, December 18, 2026, the description, program `pengvin`, the
     unchecked and Radicle lines, and **Add to the app menu** on
     (`3-review.png`). Don't install was pressed: Install would have
     changed this computer through Kyle's gimbald, which is 0.68.0 and has
     no `InstallFlake`.
  - Found: the build log stayed at its first lines while the build went on.
    Fixed afterwards: it now follows the newest line (`scroll_mark_onscreen`
    on an end mark). Not seen live after the fix, because the second run's
    build would be instant.

## Not done / for Kyle

- **The build VM runs** (brief step 6) weren't done: the VM's drive isn't
  mounted. The real installs on this desktop weren't pressed either, since
  they would change the system.
- Kyle's gimbald (0.68.0) doesn't know `InstallFlake`/`StageFlakes`, so
  installs need this release on the machine first.
- "Descends from" (D1) is decided by commit time, not by git ancestry: Nix
  gives no history for GitHub tarballs. A commit that isn't later reads as
  a rewritten history.
- The NixOS-first row looks up the guessed name only (≥ 4 letters), so a
  package named differently isn't found.
- PengVIn's own Update button still can't work under Nix (not in this
  brief).

## check.sh

`scripts/check.sh` passed: fmt, clippy `-D warnings`, 1,341 tests on a
private headless Mango, the release build, and `cargo deny` ("all checks
passed"; the yanked `serde_derive` warning as before).
- The first full run stopped on a clippy "very complex type" in the new
  gimbald test. Fixed with a type alias.
- The second run had one failure in gimbal-portal's
  `app_states_come_from_mango_and_changes_are_signalled` (empty window list
  in 0.2 s). It ran while PengVIn was compiling on every core and a live-check
  Mango was up, and it passed in the final run with the machine quiet.

## Released

Dec 19 (Kyle: "Release M48 and M49"), together:
- **Gimbal Manager 0.69.0:** `a5b7ffa` (the version, on top of M48 `f2ca3ba`
  and M49 `9bde3fd`). Tag `v0.69.0` at `a5b7ffa`; check.sh passed on it
  (1,341 tests).
- **gimbal-nix:** main = stable = `7f9ef2a`: M48 `4e6afb4`
  (`lib/program-packages.nix`), M49 `be1d319` (apps.json `flakes`,
  `checks/apps-flakes`), then the input bump with CHANGELOG 0.69.0 and
  "Gimbal OS 094f370." under the Dec 18 weekly update. Kyle's system built
  from it.
- **Package cache:** gimbal-cache `24ecf37`, 14 paths, verified.
- Still not run: the build VM steps (drive not mounted).
