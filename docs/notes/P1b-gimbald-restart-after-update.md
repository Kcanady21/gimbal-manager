# P1b: a new gimbald takes over after an update

Built by Claude, Dec 5, 2026 (Kyle: "10 minutes is fine, build it with
0.5.0"). Brief: `../gimbal-manager-prompts/P1b-gimbald-restart-after-update.md`
(R1–R8, R2 = 10 minutes, Kyle). It ships with 0.5.0 (R8), on top of P5c
(`3aa8a70`). Evidence is in `../gimbal-nix-prompts/p1b-logs/`.

## What it fixes

After an update, the old gimbald kept running until a reboot. The module
has `restartIfChanged = false`, so a switch never kills the gimbald running
it, and gimbald never exited on its own. Now:
- **A switch that installs a newer gimbald** makes the running one exit as
  soon as it's idle. If it's in the middle of a job, it finishes first.
  This covers `gimbal update`, `gimbal apply`, a hand-run `nixos-rebuild`
  and gimbald's own jobs. The next call starts the new one (D-Bus
  activation).
- **gimbald exits after 10 minutes idle** (`services.gimbald.idleExitSeconds`,
  default 600, 0 = never).
- **It never exits during a job or while the password is being asked.**
- **A stop, shutdown or reboot lets the running job finish,** rollback
  included, before gimbald exits.
- **Gimbal Manager never waits forever** for a gimbald that went away
  mid-job. A call that lands just as gimbald exits is sent once more.
- **Job logs aren't overwritten:** numbers continue from the highest
  `logs/job-N.log`.

## Different from the brief: `Retire()` instead of signals

The brief used SIGHUP and SIGTERM through `glib::unix_signal_add_local`.
glib 0.22 doesn't have that any more. It moved to a separate `glib-unix`
crate, which isn't on this machine, and adding a crate needs a download.
So gimbald instead takes a D-Bus call:
- **`Retire()`** means "exit once idle". gimbald checks the caller is root
  (`GetConnectionUnixUser`), and anyone may call it under `--test-session`.
- **`ExecReload`** (`gimbald-reload`) runs on a switch that changed the
  unit, because of `reloadIfChanged`. It calls `busctl --auto-start=no …
  Retire`.
  - When the answer is "No such method", the gimbald predates P1b and gets
    SIGHUP once, which ends it. That's the one-time handover.
  - The command always exits 0, because a failed reload fails the switch.
- **`ExecStop`** (`gimbald-stop`) calls `Retire`, then waits for gimbald to
  exit, capped by `TimeoutStopSec` (30 min).
  - A gimbald from before P1b is left to systemd's SIGTERM, as before.
  - When the call fails because gimbald is already exiting, or the bus is
    gone, it waits 5 s at most.

R1's other points are unchanged:
- reload, never restart;
- `restartIfChanged = false` stays as the documented reason;
- nothing compares store paths.

## Step 0: what the pinned switch tool does

Read in nixpkgs `8ce6465`'s `switch-to-configuration-ng` (`src/main.rs`
lines 715–745 and 2462–2525) and `nixos/lib/systemd-lib.nix`:
- **`reloadIfChanged = true`** writes `X-ReloadIfChanged=true`. That
  replaces `X-RestartIfChanged=false` in the unit.
- **A changed unit with that flag goes on the reload list.**
- **A failed reload sets exit code 4,** so the switch fails. That's why
  `gimbald-reload` always exits 0.
- **If the unit isn't running at reload time, the switch starts it
  instead.** That's harmless: it's the new gimbald, and it exits again
  after 10 minutes idle.

## How it's built

- **gimbald (`service.rs`):**
  - `Daemon` gains `in_flight` (calls from arrival to the end of their
    `dispatch`: password prompt, job, rollback), `stale`, `closing`, and an
    idle-timer generation;
  - `check_idle` runs after every call ends and on `Retire`. It closes when
    stale, else arms the timer;
  - `close` releases the name, answers `Error.Restarting` for 1 s, flushes,
    and ends the main loop, exit 0;
  - `Finished` is flushed before `busy` clears;
  - `next_job_number` reads `logs/`;
  - **test-only settings** (`--test-session`): `GIMBALD_TEST_AUTH_DELAY_MS`
    (a slow password) and `GIMBALD_TEST_CLOSING` (answer the first call
    with `Restarting`).
- **gimbald (`main.rs`):** `GIMBALD_IDLE_EXIT`, default 600, read in both
  modes.
- **The client (`gm-system`):**
  - `job()` sends the call once more when it got no job id and
    `retryable`: `Error.Restarting`, `ServiceUnknown`, `NameHasNoOwner`, or
    `NoReply` from a disconnect. Never after a timeout;
  - a fresh fd list goes with each attempt;
  - it watches `NameOwnerChanged` for the owner it saw after the reply. If
    that owner goes away mid-job, it returns "Lost contact with gimbald
    before job N finished. Its log is /var/lib/gimbal/logs/job-N.log.",
    after a 0.5 s grace for signals still being delivered;
  - `busy()` is documented as starting gimbald.
- **The module (`nix/gimbald.nix`):** `reloadIfChanged`, `ExecReload`,
  `ExecStop`, `idleExitSeconds` with `GIMBALD_IDLE_EXIT`, and the comments.
- **The D-Bus policy:** unchanged rules (interface-wide), comment updated.

## Checks

- **[observed] `scripts/check.sh` passes:**
  - gimbald 21 session tests and 1 unit test;
  - gm-system 22, gm-core 89, UI 44;
  - the release build and `cargo deny`.

  The new session tests run gimbald through real D-Bus activation on a
  private bus (`Setup::activated`, a wrapper that records each PID and
  exit status). They passed three runs in a row:
  - idle exit, status 0, the name freed. The next call starts a second
    gimbald whose signals the client follows, and the log is `job-2.log`;
  - no exit during a 2 s job with a 1 s idle time, nor during a 2 s
    password prompt;
  - `Retire` while idle: exits at once, status 0;
  - `Retire` mid-job: the job finishes, then gimbald exits, and the next job
    runs on a new gimbald;
  - `Retire` during a failing install: rolled back, the failure message
    sent, then exit 0;
  - `kill -9` mid-job: the client returns "Lost contact … job 1 …" in under
    4 s;
  - a call answered `Error.Restarting`: sent once more, done by a second
    gimbald, and the first exited 0.
- **[observed] `checks.gimbald` (the NixOS VM test) passes** in the build
  VM (`gimbald-vm-test.log`). It sets `idleExitSeconds = 15` and adds a
  `next` specialisation: the same package copied to another store path.
  - **Idle:** "idle for 15 s; exiting", the unit inactive, result success.
  - **A switch made outside gimbald** while it ran:
    - the switch reloaded it ("asked to retire") and succeeded;
    - gimbald exited with result success;
    - the next call ran the `next` binary (`/proc/MAINPID/exe`).
  - **Logs** were `job-1`…`job-4`, with no number used twice.
  - **`systemctl stop`** went through `Retire`, with result success.
  - The first run failed on my test setup, not gimbald: the copied package's
    `bin/gimbald` is a compiled wrapper, which `grep -I` skipped. It now
    uses a same-length path swap in binary files too.
- **[observed] The build VM, real switches** (installed-style `gimbal`
  config with gimbal-manager from this tree, VM-only):
  1. **The one-time handover** (`transition-switch.log`):
     - the running gimbald was a 0.4.1 build without `Retire` (PID 960760);
     - `nixos-rebuild switch` (as `gimbal update` does) reloaded it, and
       the fallback SIGHUP ended it;
     - the switch succeeded, and the unit was inactive with result success.
  2. **A real install** (`new-gimbald-install.log`): `gm-apps
     install-nixpkgs hello` started the new gimbald (`h9cj5…-0.5.0`), which
     rebuilt the system and installed hello.
  3. **gimbald's own switch** (`own-switch.log`). A trivial change gave a
     new store path, the lock was updated, then `gm-apps apply`:
     - the switch reloaded gimbald mid-job ("asked to retire");
     - the job finished ok, and gimbald exited with result success;
     - the next call (`remove hello`) ran the newer build (`03mk6…`);
     - logs carried on from job-4 to job-6, with job-1 to job-3 kept.
  4. **Idle** (`idle-10min.log`): after its last job, gimbald logged
     "idle for 600 s; exiting" at 06:51:28. The unit was then inactive,
     result success.

  The build VM is back on its normal `gimbal-vm` config afterwards
  (`deploy-restore.log`).

## For the release notes

> After this update, let `gimbal update` make the first switch, rather
> than installing an app in Gimbal Manager at the same time. The gimbald
> already running doesn't know how to hand over yet, so the update ends it
> once. If it's in the middle of a job then, that job stops without
> finishing.

## Left for the laptop

1. After `gimbal update` brings this release, install an app from Gimbal
   Manager, then `systemctl status gimbald`: the running binary is the new
   one.
2. Ten minutes later, `systemctl status gimbald` shows it inactive, not
   failed.

## Not done

- Moving `gimbal update` / `gimbal apply` onto gimbald, and stopping two
  rebuilds from running at once (SCOPE-APPS.md's P5 item).
- Pruning old job logs.
- A shorter stop timeout for reboots.
