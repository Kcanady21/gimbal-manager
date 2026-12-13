# M40: apps update automatically in the weekly window, with a switch per app

**Released Dec 12, 2026 as 0.49.0** (Kyle: "Release M40"): tag `v0.49.0`
at `f4088ee` ("Release 0.49.0" on `0e6b281`, the Library row switches, on
`229ffc0`, M40); check.sh passed on the release commit, all of it (810
tests, the search-scroll flake didn't show; log
`../gimbal-nix-prompts/m40-logs/check-release.log`). gimbal-nix
main=stable=`a77c9a4`; Kyle's system built with `gimbal-manager-0.49.0` and
the `stage-updates` rule in polkit's `10-nixos.rules`; cache gimbal-cache
`dd2869e` (14 paths). Brief:
`../gimbal-manager-prompts/M40-auto-update-switch.md`. Builds on HANDOFF-20
(0.48.0).

Before this, no app installed its own update: the weekly run only checked
and downloaded (P5d U1), except Maya since 0.48.0. Now:

| Kind | Weekly window (apps switched on) | Default |
| --- | --- | --- |
| Flatpak | installed, no password | on |
| Project Maya | `gimbal-maya update --if-idle`, as before | off for a new setup, kept on where Maya was set up before M40 |
| .deb, AppImage | downloaded and checked, handed to gimbald, built into the nightly prepare, installed by the next **Update now** (one password) | on |
| NixOS apps, other recipes | no switch: "Updates with Gimbal OS" | — |

With the switch off, an app is still checked and listed, and **Update** /
**Update all** still install it. Only the window skips it.

## What changed

- **gm-core `auto_update`** (no I/O): `auto-update.json` (`{"version": 1,
  "on": [...], "off": [...], "maya_carried": true}`), read as the defaults
  when missing, broken or newer (with a log line); the defaults table
  (`default_on`: on, Maya off); D2's carry-over (once: an existing clone
  puts `maya` in `on`; afterwards a new setup starts off and a switch-off
  stays off); which kinds get the switch (`switch_for`); the week's record
  (`Week`: updated, failed with reasons); the notification's line
  (`week_line`); Part C's `Staged` (`prepared/staged.json`), `ReadyApp`,
  `LeftOut` and `merge` (the same `apps.json` change Update makes: the
  chosen mode, who updates it and the link are kept; only newer versions of
  installed apps). `Prepared` (`state.json`) gained `apps` and `left_out`.
- **gm-system `auto_update`**: the file under `glib::user_config_dir()`,
  written whole (temp + rename); `load` runs the carry-over and saves it
  (a newer schema's file is left alone); the week's record in the cache.
  `Client::stage_updates` passes the files as file descriptors.
- **gimbald** `StageUpdates(a(hsss))` (staged.rs): each file gets
  InstallDeb's/InstallAppImage's own checks (`prepare_deb`,
  `prepare_appimage`), must be a newer version of an installed app, goes
  into the store with a GC root `staged-ID`, and into `staged.json` (0644).
  Nothing installs. New polkit action
  `io.github.kcanady21.gimbal.stage-updates` (auth_admin by default); the
  NixOS module adds a rule letting **wheel** members do it with no
  password, since the weekly run is a user timer with nobody to ask.
  - **Prepare** (update.rs): with staged updates it builds a copy of
    `/etc/nixos` (`prepared/config`, `cp -a`) with the merged `apps.json`;
    the installed one is never touched. An update whose derivation fails
    is left out (recorded in `left_out`, dropped from `staged.json` and its
    root), and the build goes on with the rest. With no newer Gimbal OS it
    builds the installed Gimbal OS plus the apps (no `--override-input`).
    "Already prepared" now also compares the apps.
  - **Update now**: takes the staged updates the prepared system was built
    with (same Gimbal OS commit, same versions), merges them into the real
    `apps.json`, points each app's root at its staged file, then the usual
    dry run, kernel guard, space check and switch. Any failure puts back
    the lock, `kernel-skip.json`, `apps.json` and the roots. With no newer
    Gimbal OS but app updates ready, it installs those ("Your apps are
    updated: …").
- **Weekly run** (`weekly.rs`): after the checks, in the same run and
  under the same `weekly_go` conditions:
  - Flatpaks switched on: one `flatpak update --system --noninteractive -y
    REF…` (and `--user`); after a failure, each alone, so each failure has
    its own reason. Switched off: a log line, nothing else.
  - Maya: only when switched on (the hourly retry too).
  - .debs and AppImages switched on: downloaded (the .deb's weekly download
    is reused), checked like Update (`Package:`, architecture, newer; the
    AppImage's id), handed to gimbald. One already staged at that version
    isn't downloaded again. The .deb file stays for the Library's Update.
  - The week's record (`~/.cache/gimbal-manager/auto-updates.json`).
- **Notification** (`--notify-updates`, D5): one line before what's
  waiting, only when the window updated or failed something: "Updated this
  week: Firefox and Project Maya. Couldn't update: Zoom (see Library).
  Ready to install: Gimbal OS and Slack." Still one notification. After
  it's sent, "updated" is cleared; failures stay for the Library until
  next week's run.
- **Library rows** (Kyle, after the first build: "visible straight away …
  next to each of the apps on the library screen along with a toggle all
  button"): each app that updates on its own has a switch at the right
  end of its row (`auto-update-ID`, tooltip "Update NAME automatically");
  an app installed more than one way gets one when only one of its kinds
  has a switch. Over the list, **Update apps automatically**
  (`auto-update-all`): on when every app is on; turning it on or off sets
  them all; hidden when no app has a switch.
- **App page** (`app_page.rs`): **Update automatically** (a switch row,
  `auto-update-<kind>`) inside the installed kind's row, saved at once;
  "Updates with Gimbal OS" (`updates-with-os`) for NixOS apps, other
  recipes and install commands' packages.
- **Library rows' subtitles**: " · Ready: installs with
  the next Gimbal OS update" for a waiting .deb/AppImage the prepare built;
  " · The automatic update didn't work: REASON. It's tried again next
  week." The apt bridge's apps (M30) get none of this.
- **Gimbal OS group**: **Update now** also shows when only app updates are
  prepared ("App updates are ready to install: Slack 4.54.1."); with a new
  Gimbal OS the prepared line adds "It includes updates for …".
- **Settings search**: "automatic updates" (or "auto update", "Library")
  finds the Library tab, one result; picking it switches tabs.
- **Export & restore (M24)**: `~/.config/gimbal-manager/auto-update.json`
  is in the home folder an export takes (not in `ALWAYS_LEFT_OUT`; a test
  says so). Restore puts the home folder back as a whole.

## Checks

- `scripts/check.sh` passed (fmt, clippy `-D warnings`, every test on a
  private headless Mango, release build, `cargo deny check`): "all checks
  passed", 808 tests (gm-core 428, gm-system 68, gimbald session 67 + 1
  ignored as before, UI 228, the rest unchanged). The search-scroll flake
  didn't show. `cargo deny` still warns about the yanked `serde_derive`
  1.0.229 (was there before; Cargo.lock isn't touched here). After it, the
  switch's subtitle was reworded (fmt and clippy rerun, clean). Log:
  `../gimbal-nix-prompts/m40-logs/check.log`.
- New tests:
  - gm-core `auto_update` (9): the file (missing, broken, newer schema,
    on and off, written whole), the defaults (Maya off, the rest on), the
    carry-over (an existing clone gets `on` once, a later switch-off stays
    off, a new setup starts off), which kinds get the switch, the
    notification line in every mix, the week's record, the merge (chosen
    mode kept, only newer updates of installed apps, `only` what was
    prepared), `staged.json`. Settings search: "automatic updates", "auto
    update" and "Library" find the Library tab, one result.
  - gm-system `auto_update` (2): the carry-over saved once, a newer
    file left alone; the export takes the file.
  - The weekly run, faked (3, `weekly.rs`): Flatpaks switched on update in
    one call per installation and the one switched off stays waiting; a
    failing Flatpak is recorded with its reason while the other updates
    (together, then each alone: 3 calls, no loop); Maya off means no call,
    on means `update --if-idle`, exit 4 is kept for the hourly retry, exit
    1 is recorded and not retried hourly.
  - gimbald session (3): staging takes newer versions of installed apps
    only (a stranger and an older Zoom are refused, nothing installs, no
    switch); the prepare builds `prepared/config` with Zoom 2.0 and Notes
    1.1, leaves out the `.deb` that doesn't build and goes on, the
    installed `apps.json` stays at 1.0, no `--override-input` without a
    newer Gimbal OS; "Update now" installs both ("Your apps are updated:
    …"), moves the roots, clears `staged.json`. A failed switch puts the
    lock, `apps.json` and the root back and keeps the update staged; the
    retry installs Gimbal OS and Zoom together ("Also updated: …"). An
    update the prepare never built isn't installed by Update now, and one
    made stale by the app's own Update is dropped.
  - UI (5, private display): the switch on a Flatpak's page (on by
    default, off writes `off`, the Library row says "Automatic updates
    off", **Update** still installs it, back on); "Updates with Gimbal OS"
    and no switch on a NixOS app; Maya's switch starts off for a new setup
    and turns on; a Maya set up before M40 stays on; a prepared `.deb`
    says "Ready: installs with the next Gimbal OS update", **Update now**
    shows with "App updates are ready to install: Slack 4.54.1.", and
    switching it off drops "Ready"; "automatic updates" in Settings search
    opens the Library. The HANDOFF-20 Maya row test now expects "·
    Automatic updates off" (a new setup starts off).
- **Live check** on a private Broadway display (:40) with the stand-in
  folder (`GIMBAL_MANAGER_FAKE_APPS`, scratch `XDG_*` under
  `/tmp/gimbal-m40`): the Library with LocalSend's failure, Slack ready,
  Spotify off, Moonlight "updates with Gimbal OS", Update now for the app
  updates alone (`../gimbal-nix-prompts/m40-logs/library-rows.jpg`);
  Spotify's page with the switch off, then on
  (`switch-off.jpg`, `switch-on.jpg`), and the file saved `"on":
  ["com.spotify.Client"]`. Everything stopped by PID afterwards;
  `pgrep -x gtk4-broadwayd` empty.
- The first build had the switch only inside the app page's kind row,
  collapsed until opened; Kyle asked for it on the Library rows (see
  "Library rows" above).

### Switches on the Library rows (second commit)

- `scripts/check.sh`: fmt, clippy and every test passed except
  `searching_opens_the_page_at_the_setting` ("scrolled past it: 1121"),
  the known search-scroll flake (same message as in the 0.46.1 and M39
  notes). Alone it passed 5 of 7 runs and failed with the same message
  otherwise; it doesn't touch the Library. 229 of 230 UI tests passed. The
  release build and `cargo deny check` were run by hand after it (both
  passed; check.sh stops at the first failing step). Log
  `../gimbal-nix-prompts/m40-logs/check-run2.log`.
- New UI tests: every app's switch and **Update apps automatically** (on
  when all are on; off sets every app off and writes all five ids; one app
  back on leaves the all-apps switch off and the rest alone; on sets them
  all); no all-apps switch when nothing has a switch. The first build's
  tests now read the row's switch instead of the old subtitle words.
- Live check on Broadway :40: the rows' switches with Spotify off and the
  all-apps switch off (`library-switches-mixed.jpg`); the all-apps switch
  turned on saved `slack-desktop`, LocalSend and Spotify as on
  (`library-switches-all-on.jpg`). Broadway itself aborted once right
  after the click (`broadway-output.c:458`, its known redraw crash); the
  file was already saved, and the restarted app showed everything on.

## What Kyle checks after release

1. Switch one Flatpak off with the switch at the end of its Library row.
   **Update apps automatically** over the list turns off too (not every
   app is on).
2. The next Saturday's window updates the other Flatpaks and not that one
   (`journalctl --user -u gimbal-update-check` shows "automatic updates
   are off; it waits for Update").
3. The Saturday notification says what was updated.
4. Maya updates if a release came out while it was idle (Kyle's machines
   keep Maya on: the carry-over runs on the first start of 0.49.0 because
   the clone exists). Check `~/.config/gimbal-manager/auto-update.json`
   has `"on": ["maya"]`.
5. A .deb update (Slack, Zoom…) switched on: after Saturday's window and
   the next night's prepare, its row says "Ready: installs with the next
   Gimbal OS update", and **Update now** installs it with Gimbal OS.

Not covered here: a real polkit check of the wheel rule (needs the
release on a real system: the weekly run logs "couldn't hand the app
updates to Gimbal: Not allowed" if it doesn't work), real Flathub
updates and a real build of a staged .deb.
