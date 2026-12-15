# HANDOFF-24 r1: fixes on top of the Qwen build

Brief: `../../gimbal-nix-prompts/HANDOFF-24-r1-fixes.md`. Report:
`../../gimbal-nix-prompts/HANDOFF-24-report.md` (r1 section). The first build
is `docs/notes/HANDOFF-24.md`; this is the r1 on top of it (gimbal-nix
`cd77aab` → r1 commit, gimbal-manager `9761ad8` → r1 commit, branch
`h24-qwen-r1` in both).

Kyle, after the model trial: carry Qwen's build forward, with these fixes.

## What changed (gimbal-manager)

All in `library_page.rs` (the Library's Gimbal OS group), plus tests:

- **F1 — a result written by this run shows at once.** The job now writes
  `nothing-new` to its status file before the report's last steps (the
  behind-upstream list), so the unit can still be running for about a minute
  when the answer is known. While the job runs, the row shows a terminal
  state (`nothing-new`, `published`, `committed`, `failed`, or a held result)
  written by this run — its `at` at or after the click's — instead of
  "Checking NixOS for new versions…". A timer-started run (no click this
  session) keeps the old behaviour: "Checking…" until the unit ends.
- **F4 — published and held together.** When a run published (or committed)
  and also held a group back, the row says both: the title is "Published:
  Gimbal OS <rev>." (or the committed wording), and under it, as the row's
  subtitle, "<what> didn't pass Gimbal's checks, so it's held back". Before,
  only the held sentence showed. Same for `committed` with a hold. A
  held-only run (nothing else moved) keeps the held sentence as its title.
- **F5 — the first seconds after a click.** The click's time is remembered
  (`job_click_at`), and whether the unit has been seen running
  (`job_unit_seen`). Right after a click, if the unit isn't `activating`/
  `active` yet and the status file still holds the previous run's result,
  the row keeps saying "Checking NixOS for new versions…" — the watcher does
  not stop on the old result. It keeps watching until a status from this run
  appears or the unit is seen running, up to 30 seconds; if the unit never
  starts in that time, the row says "Couldn't start the update check.".
- **The unit a click starts can be overridden for tests.**
  `GIMBAL_MANAGER_TEST_OS_JOB_UNIT` points the test build at a separate test
  unit (e.g. `gimbal-os-weekly-h24test.service`), so the live click test
  never starts or touches Kyle's installed `gimbal-os-weekly.service` (the
  r1 brief's testing rule). Production never sets it; the tests' stand-in is
  unaffected.
- `os_job_unit_active` asks for the unit's `ActiveState` and counts both
  `activating` and `active` as running: a oneshot unit is `activating` for
  its whole run, which is what the row's "while the job runs" means.
- The watcher also stops on a job that stopped without finishing (a
  `checking`/`testing` status older than two minutes with the unit gone), so
  a killed job can't leave the watcher ticking forever.

## Tests

- `os_job_words_say_what_the_check_is_doing_in_plain_words`: updated for the
  row's title + subtitle; covers F1 (a fresh result while running), F4
  (published/committed + held), the held-only run.
- `os_job_words_cover_the_first_seconds_after_a_click` (new, F5): the stale
  status at the first poll keeps the row on "Checking…"; a status from this
  run or the unit seen running hands the row back to the status file; 30
  seconds without the unit gives "Couldn't start the update check." — with
  and without a status file.
- `the_row_keeps_checking_while_the_clicks_unit_has_not_appeared` (new, F5,
  widget level): a previous run's result in the status file + a click + the
  first poll: the row still says the check is running.
- `the_library_row_shows_the_publishing_jobs_result`: the published+held
  case now checks the title and the subtitle.

## What changed (gimbal-nix) — see the report

F1 (the job's order), F2 (the offline "newer candidate" rule), F3 (only a
failed check records a revision) and F6 are in `checks/os-weekly/run.sh` and
`checks/os-weekly/gimbal-os-weekly.service` in the gimbal-nix repo.

## Released (Dec 15, 2026)

Kyle: "Yes, release it". Released as Gimbal Manager 0.57.0: tag `v0.57.0` at
`80e3296` (this r1 `aa9110a`, plus `a837418`: the held line ends with a
period). `scripts/check.sh` passed on the release commit (gm-ui 278, gm-core
470, clippy, release build, cargo deny). gimbal-nix main = stable = `e9e18f0`
(with the job's side, `cd77aab` + `1127f32`); Kyle's system built with
`gimbal-manager-0.57.0`. The publishing job's unit was refreshed with
`checks/os-weekly/install.sh` (comment and description only; the timer stays
Fridays 03:00).
