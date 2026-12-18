# AI7b: Maya's recommended model in one click

Built Dec 18, 2026 by Claude (Kyle: "Build it here"), on 0.65.0 (`c29b20b`).
Brief: `../gimbal-manager-prompts/AI7b-maya-one-click.md`. It needs
gimbal-nix HANDOFF-25 (`935c235`, local, not pushed): `gimbal-maya setup
--models DIR --model NAME --yes` and `features: ["setup-yes"]` in
`status --json`.

## Step 0's answers

1. **The system's gimbal-maya** is still stable's revision 2 (no
   `features`): HANDOFF-25 isn't pushed. The live run below used a
   stand-in that answers as HANDOFF-25's does. Its real behaviour was
   checked in HANDOFF-25 (`gimbal-nix-prompts/HANDOFF-25-report.md`).
2. **A transient unit** (`systemd-run --user --collect --unit
   gimbal-ai-setup-maya-test1 /bin/sh -c 'exec > log 2>&1; STAND-IN; echo
   $? > rc'`, a stand-in printing a line a second):
   - the log grows while it runs;
   - `systemctl --user stop` ends it, and **no `.rc` is written** (the
     shell is stopped too);
   - a run to the end writes `0`.

   The unit belongs to the user manager, not to whoever started it, so a
   director restart can't stop it. The live run below restarts a real
   director during a setup.
3. **Maya's progress lines** (v1.2.27, a scratch clone, never Kyle's own):
   - the download (`maya.py` ~5305):
     `"{have:.1f} / {total:.1f} GB ({pct:.0f}%) · {MB/s} MB/s · {h} h {mm} min left · {n} files at once"`;
   - a single file (`setup.py` ~811): `"{name}: {have:6.2f} / {total:.2f} GB ({pct}%)"`;
   - copying an imported file: `"copying {name}: {a:.1f} / {b:.1f} GB"`.

   All are "X / Y GB", so the director fills the bar from them
   (`progress_of`, tested with all three). The engine build prints, with
   no terminal, a line every 60 s ("building maya-qwen4moe: N of M files
   (P%), m:ss"); there the bar pulses.
4. **Maya running during a setup:** Qwen4's setup (`set_up_qwen4moe`)
   runs `build_step(…, "maya-qwen4moe")`, which rebuilds the engine a
   running Qwen4 Maya runs from, in the shared build folder. It also reads
   the cards' memory to suggest a quant, and a running Maya holds most of
   it. I couldn't show that's safe, so the brief's second branch is built:
   the director refuses with 409 `maya-running` ("Project Maya is running.
   Stop it first, then install."). Gimbal never stops Maya itself.
5. **Transient units in the director** (`engines/mod.rs` `start_unit`)
   bind the unit to `gimbal-ai.service` (`BindsTo`). That's the opposite
   of what this needs, so `maya_job.rs` builds its own `systemd-run` line
   with the same flags minus `BindsTo`, in `background.slice` (the
   compile shouldn't slow the desktop). `engines::systemctl` is reused
   for `is-active` and `stop`.

## What was built

**The director** (`crates/gimbal-ai`):
- `director/maya_job.rs` (new): `models.download.maya {folder, model,
  title?, then?}`.
  - **Checks:** the model name (`[A-Za-z0-9._/-]`, not starting with
    `-`), a full-path folder, one Maya job at a time (409 `busy`),
    `status --json`'s `setup-yes` (409 `old`), Maya not running (409
    `maya-running`), `gimbal-maya check --models` (400 with its reason).
  - **The unit** `gimbal-ai-setup-maya-<job>`. The brief said
    `gimbal-ai-maya-setup-…`; I swapped the words so the name can never
    match `own_units`' `gimbal-ai-maya-*` pattern for Maya's engine. It
    runs `/bin/sh -c 'exec >log 2>err; gimbal-maya setup --models "$4"
    --model "$5" --yes; printf rc > rc'`, every path as an argument of its
    own. Only stdout goes to the log: gimbal-maya's `die` writes to both
    streams in `--yes` mode, so the reason isn't shown twice.
  - **The follower thread** reads the log every `download_poll`:
    - the newest whole line is `message`; Maya's download numbers fill
      `bytes`/`total`, other lines zero them;
    - it ends on the `.rc` (0 done, 3 / 5 / other failed with their words
      and `exit`), or on the unit gone with no `.rc` ("stopped
      unexpectedly");
    - it checks `is-active` every 5th look.
  - **Done:** scan, the first Maya model whose name has `maya_model`,
    `then.context`, a quick calibration (as for Hugging Face picks).
  - **Pause** stops the unit; **Resume** runs it again (the old log kept
    as `.log.1`); **Cancel** stops it and deletes nothing.
- `director/download.rs`:
  - `Job` gains `kind` (default `"hf"`, so 0.65.0's `downloads.json`
    still loads), `maya_model`, `unit` and `exit`;
  - pause/resume/cancel hand Maya jobs to `maya_job`;
  - `restore` follows a `running` Maya job again instead of pausing it;
  - `stop_all` leaves Maya jobs alone;
  - the "same files already downloading" check counts only Hugging Face
    jobs.
- `director/control.rs`: the method, in `spawn_blocking`, because
  `status --json` asks GitHub.
- `docs/director.md`: **Maya's setup as a download (AI7b)** replaces the
  old "Maya's tiers don't use these" paragraph.

**Gimbal Manager** (`crates/gm-ui`):
- `local_ai_install.rs`:
  - **`install_maya`:**
    - Maya installed: Maya's folder question, its accept now "Install
      Qwen4 35B-A3B", then `maya_one_click`. That calls
      `models.download.maya` with the pick's model, title and starting
      context, and notes "Downloading. It carries on with this window
      closed." On `old` it opens Maya's terminal setup with `MAYA_PICK`,
      as 0.65.0 did; other refusals show their words.
    - Maya not installed: the recipe first, with the card's pick kept
      (`set_card_maya`, an hour at most).
  - **`call_coded`** gives the director's error code; `call` uses it. The
    timeout is 60 s for this method.
  - **`downloading()`** matches Maya jobs by kind and model.
  - **Downloads rows for Maya jobs:**
    - Maya's line, or "Starting Maya's setup";
    - "Paused. Maya keeps what it downloaded.";
    - "Stopped. Maya kept what it had downloaded, and installing again
      carries on from there.";
    - the bar fills from Maya's numbers, else pulses on each update;
    - Cancel is called **Stop**, and its question says Maya keeps its
      files;
    - "Open Maya's setup" on a job that ended with exit 3 (the terminal
      setup in the job's folder).
- `maya_setup_ui::after_install`: with the card's pick waiting
  (`take_card_maya`, once), the Store's "Project Maya is installed" question
  says "Install Qwen4 35B-A3B" and starts the job; without it, as before.

**Tests** (every new widget is `agent-local-ai-…`; the D16 walk passes):
- director: `download_tests.rs`, six new tests. They cover:
  - the unit's line (no `BindsTo`, `--yes`);
  - lines to `message`, half lines waiting, bytes from Maya's numbers and
    back to 0;
  - done;
  - refusals: old, running, bad names, a relative folder, check's reason
    word for word, busy;
  - exits 3 / 1 / unit gone;
  - pause, resume (new unit, `.log.1`), cancel keeping Maya's files;
  - a restarted director finishing a running job;
  - a 0.65.0 job without `kind`.

  `maya_job.rs` has unit tests for the progress parser, the words and
  the names.
- gm-ui `tests.rs`:
  - `a_maya_pick_installs_through_mayas_own_setup_in_downloads`: the
    question, the call with `qwen4` and 65536, no terminal, the card giving
    way, `old` → terminal + `MAYA_PICK`, `maya-running` said as it is;
  - `mayas_job_in_downloads`: each state's words, Pause, Resume, Stop's
    question, "Open Maya's setup" in the job's folder;
  - `the_card_s_maya_pick_carries_on_after_the_store_installs_maya`;
  - the fake director answers `models.download.maya` (and `maya_error`).
  The test also covers `EXPLAIN_PICK` as the question's line;
- `ai7b_shots` (ignored, run by hand with `GM_SHOTS=DIR`): renders the
  shots below on the private display.

**Found while checking, fixed:**
- **The folder question promised a size check `--yes` skips.** It said
  "Maya's setup shows the exact size before it downloads anything". The
  card's route (and the Store's question after a card install) now uses
  `maya_setup_ui::SPEC_PICK`, whose line is "Maya picks the version that
  fits this computer and starts downloading it as soon as you choose. You
  can follow it in Downloads." (`gm_core::maya_setup::EXPLAIN_PICK`).
- **Right after Install, the card could still offer Install.** It
  redrew only when a download finished, and `refresh` drew it before the
  downloads came. This was in AI7 too, for Hugging Face picks.
  `refresh_downloads` now redraws the card every time, and on a just-
  finished download asks `recommend` again, so the card says Installed.

## Checks

- `scripts/check.sh` passed: fmt, clippy `-D warnings`, 1,279 tests on a
  private headless Mango (0.65.0 had 1,267), the release build, cargo
  deny. See the last run below.
- **Live, Dec 18:** the release `gimbal-ai serve --port 13355`, with
  scratch `XDG_*` under `/tmp/gimbal-ai7b/live` and a stand-in
  `gimbal-maya` first on its `PATH`. The stand-in answers HANDOFF-25's
  `status --json` with `setup-yes`, and its `setup` prints Maya-like
  lines for about 35 s. `systemd-run` and `systemctl` were the real user
  manager's. The scratch runtime folder had links to the manager's
  `systemd/` and `bus`: `systemctl --user` looks for them there, and a
  real gimbal-ai unit has the real folder. Called over the control
  socket:
  - `models.download.maya {folder, model: "qwen4", then: {context:
    65536}}` → `{job: 1, unit: "gimbal-ai-setup-maya-1"}`. The unit ran
    `/bin/sh -c … gimbal-maya setup --models … --model qwen4 --yes`.
  - `models.downloads` showed "=== Step 1: checking this PC ===", then
    "4.0 / 30.0 GB (15%) · 850 MB/s · …" with bytes 4 GB of 30 GB, then 16
    of 30.
  - **The director stopped (SIGTERM) and started again mid-download:**
    the unit stayed `active`, and the new director listed the job as
    running ("building maya-qwen4moe: 100 of 300 files (33%)"). It ended
    `done`, exit 0, `models: ["qwen4-35b-a3b-q4"]` (the scan found the
    stand-in's Maya model). `settings.json` got `"context": 65536` for it,
    and the log has `download-started kind=maya`, `calibrate-queued
    mode=quick` and `download-done`. The calibration then failed because
    the stand-in can't start a model; nothing was loaded.
  - **Pause** at 6 GB: unit inactive, no `.rc`, state paused. **Resume:**
    a new unit, `maya-2.log.1` kept, running again. **Stop:** cancelled, and
    a file in the models folder still there.
  - The scratch director's leftover check stopped nothing (no
    `leftover-stopped`). There were no `gimbal-ai-*` units before or after.
    Kyle's own `gimbal-ai` stayed active and untouched (its own socket
    and port), and real Maya was never run.
  - Afterwards: the scratch director stopped by PID, no
    `gimbal-ai-setup-maya-*` unit left, nothing on 13355,
    `/tmp/gimbal-ai7b/live` deleted.
- **Shots** (`docs/notes/ai7b-shots/`, rendered on the private display by
  `ai7b_shots`):
  1. `1-card-tier-5b.png`: the card;
  2. `2-mayas-folder-question.png`: the question with "Install Qwen4
     35B-A3B" and the new line;
  3. `3-downloads.png`: a downloading row with Maya's numbers, a building
     row with the pulsing bar, Paused, finished without a model ("Open
     Maya's setup", Try again, Stop), Stopped;
  4. `4-card-while-downloading.png`: "Downloading (see Downloads)";
  5. `5-stop-question.png`: "Stop Maya's setup?".

## What differs from the brief

- **The unit's name** is `gimbal-ai-setup-maya-<job>` (brief:
  `gimbal-ai-maya-setup-<job>`), so it can't match Maya's `gimbal-ai-maya-*`
  pattern in `own_units`.
- **Maya running is refused.** That was the brief's second branch, because
  step 0 found the setup rebuilds the running engine. Resume checks it
  too.
- **Only stdout goes to the log** (stderr to `.err`), so gimbal-maya's
  reason isn't doubled.
- **The card's Maya install while Maya is missing** keeps the pick for an
  hour at most, in a thread-local the Store's after-install question
  takes once.
- **Two fixes beyond the brief:** the question's line, and the card
  following Downloads (above).
- **The folder isn't added to the director's scan folders:** Maya's
  adapter lists its models.

## Still to check by hand (after release, Kyle's word)

This needs gimbal-nix HANDOFF-25 (`935c235`) in `stable` with this
release, or before it.
- On the desktop, with Maya stopped: AI tab → Local AI. The card shows
  Qwen4 35B-A3B only if this Maya model isn't in Models yet; Kyle's has
  `qwen4-35b-a3b-q4`, so it says Installed. To try it, remove that model
  or try it on the laptop if its card has a Maya tier.
- Install → the folder question → Install Qwen4 35B-A3B. Downloads shows
  Maya's lines: about 30 GB (FITQ-4.0bpw), then the engine's build.
- Pause and Resume during the real download: Maya carries on from what it
  has.
- `systemctl --user restart gimbal-ai` during it: the row is still there
  and carries on.
- At the end: Installed on the card, the model in Models with 65,536
  context, a quick calibration.
- With Maya running: Install says "Project Maya is running. Stop it first,
  then install."

## Released

Dec 18 (Kyle: "Release both"), together with gimbal-nix HANDOFF-25:
- Gimbal Manager **0.66.0**: tag `v0.66.0` at `bb75aba` ("Release 0.66.0"
  on `b0746c2`). check.sh passed on the tag's commit (1,279 tests).
- gimbal-nix main = stable = **`0eefb9a`**: the input bump, CHANGELOG
  0.66.0 and "Gimbal OS dbeed79." under 0.65.0, on HANDOFF-25 `935c235`.
- Kyle's system built from it without switching: `gimbal-manager-0.66.0`
  and `gimbal-maya-3`.
- Package cache gimbal-cache **`430baf9`**: 14 paths, verified from Pages.

After `gimbal update`: `systemctl --user restart gimbal-ai`, then the
checks under "Still to check by hand".
