# HANDOFF-24: Check for updates starts the publishing job; the Library row shows it

Brief: `../../gimbal-nix-prompts/HANDOFF-24-updates-reach-stable-when-ready.md`.
Report: `../../gimbal-nix-prompts/HANDOFF-24-report.md`.

Kyle, Dec 13: "Literally if I click check for updates it should check for
updates on that moment. If I don't manually check then just use the weekly
update." and "Check when user manually clicks update or once a week. Checking
hourly is not necessary or wanted."

The publishing job (`gimbal-nix checks/os-weekly/run.sh`, `gimbal-os-weekly.service`)
has exactly two triggers now: Gimbal Manager's **Check for updates**, or
`gimbal-os-weekly.timer` on Friday. Nothing else. The job's behaviour is
unchanged; this brief is about *when* it runs and *what the Library says
while it does*.

## What changed (gimbal-manager)

The Gimbal OS group at the top of the Library gets a row under the version
(`library_page.rs`, widget `os-job`) that follows the publishing job:

- **Check for updates** (`os_job_click`, called from the Library's button in
  `apps_page.rs`) asks for the unit (`systemctl --user show --property=LoadState
  --value gimbal-os-weekly.service`). Installed → `systemctl --user start
  --no-block gimbal-os-weekly.service` as the user; the job's own lock keeps a
  run that's already going from starting twice. Not installed (everyone but
  Kyle's desktop) → the click checks what's published, exactly as before; no
  setting, nothing else built for it.
- While the job runs, the row is read from the job's status file
  (`~/.local/state/gimbal-os-weekly/status.json`, written by `run.sh` at every
  step) every three seconds (`os_job_watch`). A click, the Library being
  built, and coming back to the Library tab all read it once too.
- The row's words (`os_job_words`), in plain words only — never "nixpkgs",
  "unstable" or "revision":
  - running: "Checking NixOS for new versions…", or once the job has moved
    something: "Testing new versions: Noctalia 5.7.0 and the login screen
    1.7.2, …";
  - "Nothing new";
  - "Published: Gimbal OS <rev>" (the row's own "A newer version is
    available" then follows from `ls-remote`, as before);
  - "<what> didn't pass Gimbal's checks, so it's held back";
  - a run that stopped: "The update check couldn't finish. <why>";
  - a committed-but-not-published run (`--no-push`): "A new version is ready
    but not published yet: Gimbal OS <rev>".
- The row stays quiet when there's nothing to say: no job installed, no
  status yet, a status older than two weekly runs, a job that stopped without
  finishing (more than two minutes ago), or the published update already
  installed (the installed revision matching the status's).

`weekly.rs` (the hourly `--check-updates` and Saturday `--notify-updates`) is
untouched: the hourly run does **not** start the job. Only the click and the
Friday timer do.

The tests' stand-in (`Source::Fake`) keeps its own copy: an
`os-weekly-installed` marker says the job is installed, an `os-weekly-running`
marker says it's running, a click is recorded in `os-weekly-starts.log`, and
the status file is `os-weekly/status.json` in the stand-in folder.

## What changed (gimbal-nix) — see the report

`checks/os-weekly/run.sh` writes the status file, keeps the failed revision of
a held-back group (so a held group is only retried on a newer candidate),
notifies once per result, and gives a published run's notification an "Open
Library" action. `gimbal-os-weekly.service`'s comment and description say the
two triggers. `GIMBAL-OS-ARCHITECTURE.md` D19 and `HANDOFF-21` decision 3 are
updated in `gimbal-nix-prompts`.

## Checks

- `scripts/check.sh` passed on the working tree: fmt, clippy `-D warnings`, the
  tests on a private headless Mango, the release build and `cargo deny`. The
  gm-ui suite is **276 passed** — four new tests:
  - `os_job_words_say_what_the_check_is_doing_in_plain_words` (the row's words
    for every state, and never "nixpkgs"/"unstable"/"revision");
  - `check_for_updates_starts_the_publishing_job_when_installed` (the click
    starts the unit; the stand-in records it);
  - `without_the_job_the_click_only_checks_what_is_published` (no job: nothing
    starts, no row, the version row as before);
  - `the_library_row_shows_the_publishing_jobs_result` (the row from the status
    file: nothing new, testing, published, held, stopped; and quiet once the
    published revision is installed).
- An earlier full run failed one gm-system sandbox test on a 30 s timing
  assert while the publishing job was building next door; on the idle machine
  it passed (74), so that was load, not this change.
- **Live** (`../gimbal-nix-prompts/h24-logs/`): the release build on a private
  headless Mango, a private D-Bus, scratch `HOME`/`XDG_*`; `XDG_RUNTIME_DIR`
  stayed the real one so `systemctl --user` works through its private socket
  and the job is seen as installed. Pictures:
  - `row-checking.png`, `row-testing.png`, `row-nothing-new.png`,
    `row-published.png`, `row-held.png`, `row-failed.png`: the Library row in
    each state of the job's status file.
  - `click-before.png`, `click-during.png`, `click-done.png`: the click on
    **Check for updates** (virtual pointer). Right after it the unit is
    `activating` and the row reads "Checking NixOS for new versions…" with the
    button disabled; a few seconds later the no-change job has finished and the
    row reads "Nothing new".
  - The red bar on top of the pictures is the test Mango config's
    `drag_tile_small`, unknown to `~/mango/build-local` (not Gimbal Manager;
    M44's notes mention the same).

## Decisions taken (no one to ask)

- **How the job is found installed:** asked for the unit, per the brief. No
  setting, no marker file on a real system.
- **When the row stops showing a finished result:** after two weekly runs
  (14 days), or once the published revision is installed. A run that stopped
  without finishing goes quiet after two minutes. Chosen so the row is current
  news, not a permanent fixture.
- **The click starts the job with `--no-block`** and reads the status file
  while it runs; the job's `flock` is what actually keeps two runs from
  overlapping.
- **`--fail-rolling` now runs a group's checks before failing them on purpose**
  (gimbal-nix), so the T3 test shows the group's VM test ran once and a second
  click doesn't rerun it. Before, it faked the failure without running the
  check, which couldn't show "one VM test run, not two".
- **The published run's "Open Library"** waits on the notification in a
  transient user unit (`systemd-run --user --collect`), so the job isn't held
  open by waiting; it gives up after a day. Whether Noctalia's notification
  center emits the action is Kyle's hand check after release.