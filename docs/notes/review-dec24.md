# Fixes from the Dec 24 review

Kyle, Dec 24: fix all 12 bugs a review of 0.77.0 (`24bf5f4`) found and reproduced. Built by Claude
on `24bf5f4`, one commit per number. gimbal-manager only: gimbal-nix needs nothing but the input
bump. Released as 0.78.0 (at the end).

Commits 1 and 2 come first so they can be released alone: PengVIn is a flake app with a newer
commit, and the weekly run of Saturday, Dec 26 would stage it.

Every new test was run on the old code first, but for the unit tests of functions that are new
(`mounts_at_or_under_a_folder`, `opened`'s). "Failed with" below is what it said there.

## What was wrong, and what changed

**1. A staged flake update stopped "Update now"** (`afad3cf`). "Update now" wanted a `staged-ID`
root in the store for each ready app, and a flake's update has none: it's only a commit. Only
`.deb`s and AppImages need one now.
- An update whose file is gone is left out, named in the message, and dropped from the staged list
  so the weekly run gets it again. The rest goes in. The nightly prepare does the same.
- The prepare's "Leaving out" loop puts a flake app back at its installed commit. The failed build
  is matched by the name of the project's own package, asked of the flake (`nix eval`).
- **Found on the way:** that loop never worked on Gimbal OS, for any kind of app. It looked for
  `builder for '…'`; Nix 2.35 says `Cannot build '…'` and `Reason: …`. **[observed]** with a real
  failing build on Kyle's desktop. `failed_builds` and `versions::failed_names` know both now, so
  the hold of a "Most up to date" app that doesn't build (M41) starts working too. The stand-ins
  for Nix speak its real words.
- Tests (`gimbald/tests/session.rs`): `a_staged_flake_goes_in_with_update_now` and
  `a_staged_flake_goes_in_when_gimbal_os_has_nothing_newer` failed with "The update for PengVIn is
  missing. Nothing was changed."; `an_app_update_whose_file_is_gone_never_stops_gimbal_os` with the
  same for zoom; `a_staged_flake_that_doesnt_build_is_left_out_of_the_prepare` and
  `a_flake_left_out_beside_another_update_keeps_its_installed_commit` with "The next Gimbal OS
  didn't build."

**2. Going back deleted the files of waiting updates** (`62247a7`). `sync_app_roots` removed every
link that isn't an app of the restored system. Staged updates that are still newer versions of its
apps keep theirs; the others go with their roots (`staged::tidy`).
- Test: `going_back_keeps_the_files_of_updates_that_still_wait`; failed with no `staged-zoom` root.

**3. Deleting a removed person's files went into mounted drives** (`6d867aa`). gimbald reads the
mount table before anything changes and again right before deleting. Anything mounted at or under
that home, `autofs` included, is a refusal that names the folder. So is a table it can't read.
- Test: `deleting_a_persons_files_never_reaches_a_drive_mounted_there` (the table is
  `GIMBALD_MOUNTINFO`); failed with "Removed Ada. Deleted ada's files."

**4. A file saved from an On room could be deleted** (`f0a414e`). Only what the room put there goes:
empty mount points, copies of shell files and of links. A file with content, or a folder with
anything in it, moves to the home under a free name (`Untitled (2).txt`) with `RENAME_NOREPLACE`,
so the kernel checks and renames in one step. One notice says which names were used, or where
something still is if it couldn't be moved.
- Test: `a_file_saved_under_a_name_thats_taken_moves_out_under_a_free_one`; failed with the second
  app's text gone.

**5. An On room left folders writable that reach outside it** (`8f41b4e`).
- Kept as they are (`READ_ONLY`): `.cache/gimbal-manager`, `.cache/gimbal-apt-bridge`,
  `.local/share/gimbal-ai`, `.local/state/gimbal-ai`; Ghostty's, PipeWire's and WirePlumber's config
  and data folders; and found by searching: `.cache/gimbal` (the welcome's downloads),
  `.config/gimbal-maya` and `.local/share/gimbal-maya` (Maya's program), `.local/state/gimbal`,
  `gimbal-session` (failed starts), `gimbal-os-weekly` and `gimbal-r-weekly` (copies the weekly jobs
  run from).
- Hidden (`PLACES`): `.local/state/gimbal-manager` (it could hold the remote desktop password) and
  `.local/share/gimbal-restore` (a waiting restore holds the person's own files, keys included).
- An app on the apt bridge keeps its own `bin/`, `from/` and `calls.log` writable, because its
  update goes there from inside the room. What the next start writes there, outside the room, now
  replaces a link instead of following it.
- `read_cache` counts a `downloaded` file only when it's a plain file directly in Gimbal's downloads
  folder, so `check_all` and both Update buttons can't be pointed elsewhere.
- Tests: `a_room_app_cant_change_what_gimbal_reads_back` (19 of 19 files were changed),
  `a_room_app_cant_read_gimbals_records_or_a_waiting_restore` (both were read),
  `a_bridged_app_starts_and_updates_in_its_room` (another app's folder could be moved),
  `a_cached_download_counts_only_from_the_downloads_folder` (a file outside was used).

**6. What installed could differ from what was previewed** (`08bc491`). `gm_system::opened` copies
the file before anything is read, into `~/.cache/gimbal-manager/opened/`, one private folder per
file. The preview, the trial, the screener and gimbald all get that copy, in the window and in
`gimbal install FILE`. It goes however the dialog or command ends; one left by a crash goes the next
time a file is opened. On btrfs it shares its blocks (**[observed]** 200 MB in 0.06 s, no space
used). gimbald's D-Bus methods are unchanged.
- Tests, each with a `.deb`, an AppImage and a tar, replaced and rewritten in place:
  `the_terminal_installs_the_file_it_checked_not_one_put_there_since` (through the real gimbald;
  the other app was installed) and `what_installs_is_the_file_that_was_previewed` (the window; the
  other file was handed over).

**7. Pinning a Flatpak always failed** (`76e99d4`). gimbald's unit has the system's own flatpak on
its path when Flatpak is on.
- Test: `nix/gimbald-test.nix` pins and unpins an id through the real service. With the old module
  it failed with "Couldn't pin org.example.Player: Flatpak isn't installed."

**8. Going back forgot which apps were held back** (`5f46135`). `apps-held.json` is one of the
recorded files. A record now also lists the files that were looked for, so one from before this
leaves today's held file alone.
- Test: `going_back_puts_the_held_apps_back_too`; failed with no held file.

**9. Export & restore dropped flake apps** (`d802e38`). `merge_apps` copies them, checked with
`flake::entry_problem`. gimbald builds each one this computer doesn't have on its own first, so a
project that's gone or no longer builds is left out and named, and the one rebuild still works.
- Tests: `a_restore_brings_flake_apps_and_leaves_out_one_that_doesnt_build`; failed with "Nothing to
  change."; `flake_apps_merge` (gm-core), run in a copy without the fix, with only this computer's.

**10. Two calls at the same moment both ran** (`59148e6`). The lock is taken right after the check,
before the first wait, and given back by every early return.
- Test: `of_two_calls_at_the_same_moment_only_one_runs`, 0, 1 and 2 ms apart; failed with both run
  and "Installed broken for tests". `a_refused_call_doesnt_keep_gimbald_busy` guards the giving
  back; it passes on the old code too.

**11. A staged flake was recorded as a change** (`865766b`). `StageFlakes` is on the list of jobs
that aren't.
- Test: `keeping_a_flake_update_for_later_isnt_a_change`; failed with the boot menu saying "Ready
  for the next update: PengVIn (+1 more)".

**12. A failed "Update now" could leave `flake.lock` moved** (`0b13b47`). Every failure puts it back.
A rebuild program that can't start is logged and counts as a failed rebuild, so every caller's own
way back runs.
- Tests: `an_update_that_stops_early_puts_the_lock_back` and
  `a_rebuild_that_cant_start_puts_everything_back`; both failed with the new commit in the lock.

## Checked

- **[observed]** Every step of `scripts/check.sh`: fmt, clippy, the tests, the release build and
  `cargo deny`. 1,536 tests passed, 3 ignored (0.77.0: 1,512 and 3). gm-ui ran in six parts side by
  side, each on a private headless Mango.
- **[observed]** `nix build .#checks.x86_64-linux.gimbald` and `.rooms`. The first pins and unpins a
  Flatpak through the real service, with the real `flatpak mask --system`.
- **[observed]** Fix 3 with a real tmpfs on `home/ada/Media`, in a mount namespace of its own
  (`unshare --user --map-current-user --mount --keep-caps`) and gimbald reading the real mount table:
  refused while mounted, the file still there; after unmounting, the home was deleted.
- **[observed]** Fix 1's two Nix commands on the real PengVIn flake: `nix eval` answered
  `pengvin-0.3.1`, the name its build has in Kyle's store; `nix build --dry-run` took the reference
  fix 9 builds.

## Not checked, and limits

- Nothing was tried on Kyle's installed system, and no real update was run. PengVIn's flake was only
  asked for its package's name and dry-run.
- No app was tried in an On room on Kyle's desktop: not ArtCraft Launcher on the bridge, not a real
  vendor app. The bridge test uses a stand-in package and does the update's file steps by hand; the
  real one needs gimbald and a password.
- **"Run once" for an AppImage still starts the person's own file**, not the copy: it installs
  nothing, and an AppImage may look for things beside itself. One swapped after the preview would
  run.
- Updates Gimbal downloads itself (the Library's Update, the weekly run) aren't copied again. Their
  folder is closed to On rooms now.
- A link the app itself made or changed at the top of its room is dropped when that name is taken,
  as before: it can't be told from an old copy of the person's own link.
- If a room's folder and the home are on different drives, or the drive can't rename without
  replacing, a file stays in the room and the notice says where. Btrfs, ext4 and XFS can.
- A kept folder that is itself a link still isn't held (known since the Dec 22 review).
- A staged flake whose new commit can't even be read (not built, read) fails the nightly prepare as
  before; "Update now" then goes on without it.

## Left for later

- **A flake switched off after its update was staged still gets it.** gimbald doesn't know about
  flake pins. **[read]** It would take: `pinned::installed` and gm-core's `entry_for` accepting flake
  ids (a marker with no package set, as for `.deb`s), and the window's switch calling `SetPinned` for
  flakes (`pinned_ui.rs`'s `Switch::Flake` arm does nothing). The prepare and "Update now" already
  leave pinned ids out. gimbal-nix should be checked with such an entry first.
- **Other settings a room app can still change** that something outside acts on: `.config/sunshine`
  (its commands run when a stream starts), `.config/systemd/user.control`, `.config/pulse`,
  `.config/mimeapps.list`, `.config/gtk-3.0` and `gtk-4.0`, `.config/gimbal-files`,
  `.config/gimbal-text`, `.config/gimbal-r` and `.local/state/gimbal-r` (R's own packages, which
  RStudio in a room has to write).

## Reviewed

By the session that wrote the review, the same day: every diff read, its own reproductions rerun
(all fixed), check.sh and both VM checks run again, and 18 of the new tests run on the old code
(all 18 fail there). Fix 1's Nix wording was seen on a real failing build with Nix 2.35.6. Three
things are left, all older than these fixes:

- **An On room can still get something run at login. [observed]** It can write
  `~/.config/systemd/user.conf`, `user.conf.d/` and `user.control/`, which the login's systemd reads
  outside the room; `~/.config/sunshine` too. `.config/systemd` and `.config/sunshine` in
  `READ_ONLY` closed both in a scratch copy, with every room test passing and
  `.config/systemd/user` still caught.
- **A name renamed or deleted at the top of the home while an On-room app is open comes back empty
  when it closes. [observed]** `move_out` can't tell bubblewrap's empty mount point from an empty
  file the app made.
- The flake switched off after its update was staged (above).

## Released

Released Dec 24, 2026 as 0.78.0 (Kyle: "Release 0.78.0"): tag `6108fb1`, gimbal-nix main = stable =
`9193121`, cache `8445d88` (verified). On the tagged commit: 1,536 tests pass, 3 ignored; fmt,
clippy, the release build, `cargo deny` and both VM checks pass. Kyle's whole system was built
before `stable` moved. Not yet tried on an installed system.
