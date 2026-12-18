# M46: the Library follows installs made outside the window

Brief: `gimbal-manager-prompts/M46-library-follows-terminal-installs.md`.
Built Dec 17, 2026 by Claude on top of `79db591` (AI6 + AI7 notes), on the
local branch `m46` in its own worktree: another session was running
`check.sh` for 0.65.0 in the main checkout at the same time.

## The bug

Kyle ran `gimbal install winboat` at 16:28. gimbald wrote it into
`/etc/nixos/apps.json`, `gimbal list` showed it and winboat ran, but the
Gimbal Manager window open since 07:41 never showed it in the Library. The
Library read `apps.json` only when the page was built, after the window's own
jobs, the sandbox run and the welcome's installs. Flatpaks were watched;
nothing else was.

## What changed

- **`apps_watch.rs`** (new, gm-ui). It watches the config folder
  (`/etc/nixos`, or the tests' fake folder) with `WATCH_MOVES`, because
  gimbald renames a temporary file over `apps.json`. It acts only on
  `apps.json`, `apps-held.json` and `apps-pinned.json` (`.apps.json.tmp`
  and other files are ignored).
  - A change waits one second, so a burst of changes reads the list once.
  - It waits longer while a job runs: gimbald writes the new list before the
    rebuild and puts the old one back if the rebuild fails. "Running" means
    a gimbald job that has sent `Progress` or `Log` but not yet `Finished`,
    the window's own job (from its start until its own refresh), or a
    sandbox run between dialogs (`page.busy`). gimbald's `Finished`, or
    gimbald going away (`NameOwnerChanged` with no new owner), restarts the
    wait.
  - Before re-reading the list, it compares the three files with how they
    were at the last read. If nothing differs (the window's own job, already
    read by its own refresh, or a failed install that was put back), the
    list isn't read again.
- **`gm_system::Client::watch_jobs`** (gm-system): it subscribes to
  gimbald's job signals from every client (`JobSignal::Running`,
  `Finished`, `Gone`). It calls nothing on gimbald, so it never starts it.
  Only `Source::System` uses it. The tests send the signals with
  `apps_watch::job`.
- **`apps_page::refresh`** now also re-reads the "Update automatically"
  choices (`auto-update.json`). Found by the pin test: refresh syncs pins to
  this window's copy of those choices, and that copy was read only at
  startup. A pin set in another window was undone as soon as this window
  refreshed. Every switch change is saved right away, so re-reading is
  safe.
- `run_then` and `run_switch` mark the window's own jobs
  (`apps_watch::own_started` / `own_ended`).

No change to gimbald, `apps.json`'s format or the `gimbal` command. There is
no periodic re-read and no Refresh button.

## Tests

gm-ui (`Source::Fake`, files written the way gimbald writes them):

- `an_install_and_a_remove_from_the_terminal_show_in_the_library`: add,
  add, remove, then `apps.json` deleted (the empty Library). That's four
  reads; `drives.json` and `.apps.json.tmp` cause none.
- `an_outside_install_shows_only_once_its_job_has_worked`: nothing shows
  while job 7 runs and the list isn't read. After `Finished` the app shows
  (one read). A failed job puts the old list back: the app never shows and
  there's no read. `Gone` mid-job: the change is read.
- `a_burst_of_changes_reads_the_list_once`.
- `pins_and_holds_made_elsewhere_show_on_the_rows`: another window's
  choice plus pin shows as "Pinned at 1.0", this window doesn't undo it, and
  its switch shows off. A hold shows, and an unpin elsewhere is followed.
- `the_windows_own_install_reads_the_list_once`: the watch makes no read
  of its own.
- `an_outside_change_keeps_the_open_page_dialog_and_scroll`: with 40 apps
  scrolled to 150 the scroll stays put after an outside add. An open app
  page and the "Turn off automatic updates for every app?" dialog stay
  through an outside remove.
- `store_results_follow_an_outside_install_and_remove`: the Moonlight
  result gains and loses "Installed".

gimbald (private bus): `a_watcher_sees_a_job_run_and_finish` (a real
`InstallDeb`: `Running(id)` then `Finished(id)`) and
`a_watcher_hears_gimbald_go_away` (`Retire` → `Gone`).

Runs:

```
scripts/headless.sh cargo test -p gm-ui -- m46 outside burst pins_and_holds own_install open_page store_results
headless.sh: private headless Mango (pid 1868807, /run/user/1000/wayland-2)
test result: ok. 10 passed; 0 failed

cargo test -p gimbald --test session -- a_watcher
test a_watcher_sees_every_job_and_gimbald_going_away ... ok   (since renamed a_watcher_sees_a_job_run_and_finish)
test a_watcher_hears_gimbald_go_away ... ok
```

`scripts/check.sh` passed on the second run: fmt, clippy `-D warnings`,
1,276 tests (`headless.sh: private headless Mango`; no `gtk4-broadwayd`
left), the release build, `cargo deny check` (advisories, bans, licenses,
sources ok), "all checks passed". The first run failed only on gm-system's
`sandbox::tests::an_installers_questions_are_answered_through_its_own_terminal`
(its 30-second limit, while the other session's `check.sh` was building at
the same time). On its own it passed 3 out of 3, in 10.3 s each. M46 doesn't
touch the sandbox.

## Still to check on Kyle's desktop (after the release)

With the Library open, run `gimbal install -y cowsay`: it appears about a
second after the command finishes, not while it builds. Then run
`gimbal remove -y cowsay`: it goes.

## Released

Dec 18 (Kyle: "Rebase and release M46 as 0.67.0"):
- **Rebase:** `m46` was rebased onto 0.66.0 (`bf3d323`) with no conflicts,
  as `0b4c2f6`, and main fast-forwarded to it.
- **Gimbal Manager 0.67.0:** tag `v0.67.0` at `44ca93d`. check.sh passed
  on it: 1,288 tests, with AI7b's and M46's together.
- **gimbal-nix:** main = stable = `4c00867` (the input bump, CHANGELOG
  0.67.0, "Gimbal OS 0eefb9a." under 0.66.0). Kyle's system built from it
  (`gimbal-manager-0.67.0`).
- **Package cache:** gimbal-cache `d54e2c5`, 14 paths, verified.
