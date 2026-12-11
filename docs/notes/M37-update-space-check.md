# M37: the update's free-space check uses the update's real size

Built by Claude, Dec 10, 2026 (Kyle: "Build M37"). The brief is
`../gimbal-manager-prompts/M37-update-space-check.md`. Logs and screenshots
are in `../gimbal-nix-prompts/m37-logs/`.

Version: Gimbal Manager 0.45.0, RELEASED Dec 10 (Kyle: "Release M37"): tag
`v0.45.0` at `9a5c1e6` ("Release 0.45.0" on top of `bff4cfb` + `e9523eb`);
gimbal-nix main=stable=`1f87a90` (input bump, CHANGELOG 0.45.0, and "Gimbal
OS 6ba37e6." under Fingerprint first). Kyle's whole system built with it
(`gimbal-manager-0.45.0`). Package cache gimbal-cache `acea1f7` (14 paths).
M36 Hermes moves to 0.46.0. check.sh on the release commit: everything
passed except the known search-scroll flake; Kyle: "Skip that test for now
if it's not relevant to this update", so it was tagged without a rerun.

## Why

The nightly prepare (P5e S5) skipped the build only below a fixed 10 GB
free. Real updates can need more: on Dec 10, Kyle's two-week catch-up
needed 12.9 GiB unpacked, and a fresh install's system needed 8.9 GiB. The
old system stays beside the new one until it's cleaned up. With 11 GB free
the old check said yes and the build would fill the drive. Below 10 GB it
said no, but quietly. The reason went only to the job log, so Library
still showed "It will be downloaded and built during the update". Update
now had no check at all.

## What was built

- **SP0, real fixtures** (Nix 2.35.6 on Kyle's desktop, as the user,
  `--no-write-lock-file`), in `crates/gm-core/tests/fixtures/`:
  - `dry-run-system.txt`: the system against `stable` eb40344. Everything
    was already in the store: 3 small builds, nothing fetched.
  - `dry-run-fetch.txt`: LibreOffice and Blender. "these 107 paths will be
    fetched (775.1 MiB download, 3.2 GiB unpacked)".
  - `dry-run-one.txt`: figlet. "this path will be fetched (1.2 MiB
    download, 5.9 MiB unpacked)".
  - The same Nix printed "These"/"This" with a capital on one run and
    lowercase on another, so the parser ignores case.
  - A dry run against a newer nixpkgs, to get a really big fixture, fails
    evaluation on purpose: gimbal-nix's package list is tied to its own
    pinned nixpkgs. So the 12.9 GiB case is a written test line, not a
    capture.
- **SP1, gm-core `sysupdate`:**
  - `read_dry_run` → `DryRun { kernel, download, unpacked }`. It reads
    `this path` and `these N paths`, B/KiB/MiB/GiB/TiB, and decimals.
    Several fetch lines add up, and a fetch line with no sizes makes the
    size unknown. `kernel_to_build` is unchanged apart from ignoring case.
  - `space_needed(unpacked)` = unpacked + max(2 GiB, unpacked/5), or 10 GB
    when Nix gave no size. The constants are `SPACE_MARGIN_MIN`,
    `SPACE_MARGIN_DIVISOR` and `SPACE_FALLBACK`.
  - `Space { need, free }` and `Prepared.space` (`serde(default)`, so old
    records still read).
  - `space_prepare_message`, `space_update_message`, `SPACE_MESSAGE_START`
    and `ready_body`.
- **SP2–SP3, gimbald `update.rs`:**
  - `kernel_check` became `dry_run`: one dry run serves both the kernel
    guard and the size.
  - `moment_ok` keeps AC power and metered, and lost its `df`.
  - A new `space_check` logs the update's size and the free space, then
    compares them. `free_bytes` reads `df` on `/nix`, or `free-bytes` in
    `--test-session`; if `df` doesn't answer, nothing is stopped.
  - The prepare's order is: up to date or already prepared → AC and
    metered → dry run → kernel guard → **space** → build.
  - A prepare that stops for space writes `state.json` with `ok: false`,
    `space` and the message. It doesn't count as "already prepared", so the
    next night tries again.
  - **Update now** checks the space right after its kernel guard. When
    space is short it puts the lock and `kernel-skip.json` back (`put_back`)
    before building anything.
  - `gimbal-client`: a space message also prints "To free space: Gimbal
    Manager → Settings → Storage (gimbal-manager --storage)". `gimbal
    status` (gimbal-nix) already prints the record's message, so it needed
    no change.
- **SP4, what the person sees:**
  - **Library → Gimbal OS** gets a warning row with **Free up space…**,
    shown while the latest version's record has `space` and free space is
    still short. Library reads the free space itself
    (`gio::File::query_filesystem_info` on `/nix`). The "It will be
    downloaded…" line hides while the row shows.
  - Update now's space message gets the same row and button
    (`after_update`).
  - **Free up space…** opens Settings → Storage at its "Free up space"
    group (earlier systems, unused system files, Trash, Flatpak), marked,
    as a search result would.
  - When there's no Storage page to open, the button is hidden and the row
    says "Delete files you don't need, then try again." instead.
  - Switching to the Library tab redraws the group (no network). Space
    freed anywhere, in Storage or Files, takes the row away at once.
  - The Saturday notification keeps its summary. Its body becomes "Gimbal
    OS needs more free space first. Open Library to see how." while the
    prepare's record says space is still short.
- **SP5, tests:**
  - gm-core: `the_dry_run_says_how_big_the_update_is`,
    `the_space_rule_adds_a_margin_to_what_is_fetched` and
    `short_of_space_is_said_in_plain_words`.
  - gimbald sessions: `a_prepare_waits_for_room_for_the_update_it_has`,
    `without_a_size_from_nix_the_prepare_asks_for_10_gb` and
    `update_now_stops_before_building_when_the_update_does_not_fit`.
  - UI: `too_little_space_for_the_next_gimbal_os_is_said_with_a_way_out`.
    The fake source gets `free-bytes`, plus `space-short` for Update now.

Worked numbers: 12.9 GiB unpacked needs 15.5 GiB, shown as "about 17 GB".
8.9 GiB needs 10.9 GiB (11.7 GB). Nothing fetched needs 2 GiB. The UI shows
GB like the Storage page (`drives::size_label`).

## Verified

- **`scripts/check.sh` passes** (`m37-logs/check.log`): fmt, clippy, every
  test on a private headless Mango (gm-core 396, gimbald sessions 64, UI
  210), the release build and `cargo deny check`.
- **One flaky UI test, not this change.** The first two full runs each
  failed `searching_opens_the_page_at_the_setting` at its Appearance
  "Corner roundness" scroll check: once it timed out reaching the top
  (`m37-logs/check-run1-flake.log`), once it "scrolled past it: 1121". M33
  saw the same flake. It passed alone 3 times (`search-test-alone.log`).
  The whole gm-ui suite passed on this change (210) and on an unchanged
  0.44.0 copy (209) on a quiet machine, and the final check.sh passed.
- **Each new test fails with its change undone**, checked on copies;
  Kyle's checkout was untouched (`mutants-a-c.log`,
  `mutant-b-and-ui-runs.log`):
  - with no sizes read, `the_dry_run_says_how_big_the_update_is` fails;
  - with `space_check` always passing, all three gimbald space tests
    fail;
  - with no Library space row, the UI test fails.
- **Live, on a private Broadway display (:37)**, using the release binary,
  a private bus, scratch `XDG_*` and a fake source (lock 2816091,
  remote eb40344, a space record, 11.2 GB free):
  - Library shows the warning row: "Not enough free space to get the next
    Gimbal OS ready. It needs about 17 GB free, and this computer has 11
    GB. …", with **Free up space…** (`library-space-row.jpg`).
  - The button opens Settings → Storage with "Free up space" marked
    (`free-up-space-opens-storage.jpg`).
  - With 20 GB free, clicking the Library tab hides the row and brings
    back "It will be downloaded and built…"
    (`library-after-space-freed.jpg`).
  - Everything was stopped by PID afterwards; no `gtk4-broadwayd` was
    left.
- **A real dry run on Kyle's desktop**, as the user, of the system against
  stable eb40344 (`m37-logs/dry-run-system-vs-stable.txt`, also the
  `dry-run-system.txt` fixture): nothing to fetch, 3 builds. M37 would need
  2 GiB, and `/nix` has 204 GB free.

## Not checked

- A real prepare or Update now on Kyle's system that stops for space (the
  session tests cover gimbald with stand-ins).
- The Saturday notification's new body on Noctalia (`ready_body` is
  unit-tested; sending is unchanged).
