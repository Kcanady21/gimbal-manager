# Project Maya's updates in the Library (HANDOFF-20, Part B)

**Released Dec 12, 2026 as 0.48.0** (Kyle: "Release HANDOFF-20"): tag
`v0.48.0` at `9024e1d` ("Release 0.48.0" on `a1448eb`); check.sh passed on
the release commit (785 tests). gimbal-nix main=stable=`aa62a62` (on
`fcc855e`, Part A); Kyle's system built; cache gimbal-cache `561928f`
(14 paths, verified).

Brief: `../gimbal-nix-prompts/HANDOFF-20-maya-follows-latest.md`. Part A
(gimbal-nix `fcc855e`, local) took the pin out of `gimbal-maya`: it now
follows Maya's latest published release, and gives `status --json`,
`latest` and `update [--if-idle]`. This part shows that update in the
Library and lets the weekly quiet window install it.

## What changed

- **gm-core `maya_update`** (no I/O): `status --json` read as `Status`
  (installed, latest, newer, running, error, summary); the row's line
  ("1.2.11 → 1.2.14 · the release's first sentence · when it happens");
  the done text; `update`'s exit codes (0 done or up to date, 4 skipped
  because Maya is answering, else failed); the weekly `Record` (the last
  status, the week Maya was busy, the release the window installed);
  `retry_go` (Maya was busy this week and the window's conditions hold
  again: AC, not metered, 2 GB free, night window or 15 idle minutes);
  the one notification's text.
- **gm-system `maya`**: `status`, `update_blocking` (the weekly run),
  `update` (streams each line, for the Library's dialog), `set_up` (the
  command and the clone exist), the record at
  `~/.cache/gimbal-manager/maya-update.json`.
- **Library** (`apps_page.rs`): when the `maya` recipe is installed and
  Maya is set up, the update check also asks `gimbal-maya status --json`
  (at most hourly unless **Check for updates** is pressed: it asks
  GitHub). A newer release:
  - Maya's recipe row becomes "Project Maya", `1.2.11 → 1.2.14 · summary ·`
    and either "Maya updates after the answer it's writing, then starts
    again; rebuilding its engine can take a few minutes" (running) or "The
    first start after the update rebuilds Maya's engine, which can take a
    few minutes" (stopped), with **Update** (`update-maya`).
  - It counts in the badge, sorts with the updates first, and **Update all**
    includes it (`Job::UpdateMaya`).
  - Update runs `gimbal-maya update` as the person (not gimbald), its lines
    under Details. A failure keeps gimbal-maya's reason. Afterwards Maya is
    asked again, and the row goes back to "Gimbal recipe · …".
  - No row when the recipe isn't installed, when Maya is up to date, when
    the latest couldn't be found, or when `status --json` fails (a log line
    on stderr only).
- **Weekly run** (`weekly.rs`, `--check-updates`): after the .debs and
  AppImages, Maya: `status --json`, then, if newer, `update --if-idle` in
  the same run. **This is the first app the window installs by itself**;
  .debs and AppImages are still only checked and downloaded (M40 covers
  them). Exit 4 marks the week; the hourly timer's later runs (which stop
  at "already ran this week") retry Maya alone while `retry_go` holds,
  until it's done or the week is over. A failure isn't retried hourly.
  Never a stop: a running Maya is only asked to update itself, and only
  when its `/status` says it's idle. M40's per-app switch goes where the
  comment in `maya_auto` says.
- **Notification** (`--notify-updates`): Maya counts as an app while its
  update waits (from the record). After an automatic update, the same one
  notification says "Project Maya is updated to 1.2.14. Its engine is
  rebuilt the next time it starts." (in the body under "Updates are
  ready: …", or as the summary when nothing else waits). Then the record
  forgets it.

## D16

With AI off the row still shows: Maya is an app Kyle installed, not an
agentic function. The D16 walk (`assert_vanilla`) still fails on any
`agent-` widget anywhere, Maya's row included; it now skips only the
AI-word rule for labels inside the `maya-update` row, which quote Maya's
own release notes (they often say "AI"). New test
`with_ai_off_mayas_update_still_shows` (its fixture's summary says "local
AI models"); `with_ai_off_nothing_agentic_exists_anywhere` passes unchanged.

## Tests

Stand-in `gimbal-maya` in the test folder (`maya_fixture`): recorded
`status --json` answers (newer, running, up to date, error, failing).

- gm-core: 7 `maya_update` tests (parse, row text, running text, exit
  codes, record, retry conditions, the notification).
- gm-system: `status_and_update_run_the_command` (status, update
  `--if-idle` exit 4, `set_up`, the record).
- gm-ui: `the_library_lists_project_mayas_update_and_installs_it`,
  `a_failed_maya_update_keeps_its_reason`, `update_all_includes_project_maya`,
  `no_maya_row_when_up_to_date_failing_or_not_installed`,
  `with_ai_off_mayas_update_still_shows`.

Run on a private display (`headless.sh: private headless Mango`), and
`pgrep -x gtk4-broadwayd` empty afterwards.

`scripts/check.sh` passed (Dec 12): fmt, clippy `-D warnings`, 785 tests
(0 failed) on a private headless Mango, the release build, `cargo deny`.
The run before it failed only `searching_opens_the_page_at_the_setting`
("scrolled past it: 1121"), the known search-scroll flake; it passed 3 of 3
alone and in the next full run.

## For Kyle

- **AI2's `delete` (Part B of `AI2-models-and-engines.md`) stops Maya when
  the model being deleted is the running one.** That's the same risk as
  stopping Maya for an update (the Nov 19 freeze). It should wait until no
  answer is in progress (Maya's `GET /status`: `busy` false, `queued` 0) or
  refuse while one is. AI2's brief is unchanged here.
- Not checked live: the weekly window's automatic install and the
  notification line (they need a real Saturday window, or
  `gimbal-manager --check-updates --now` after the release), and a running
  Maya updating itself.
