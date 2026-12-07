# M18: Settings → Privacy

Built by Claude, Dec 7, 2026. Kyle: "Build as written" (PR4 and PR5 as
written). The brief is `../gimbal-manager-prompts/M18-privacy.md`. Logs and
screenshots are in `../gimbal-nix-prompts/m18-logs/`.

Version: Gimbal Manager 0.27.0, released Dec 7 (Kyle: "Release 0.27.0"): tag
`v0.27.0` at `690e627`; gimbal-nix main=stable=`0b24c15` (input bump only)
with `m18-logs/relock.log`, `deploy-release.log`, `publish-cache-0b24c15.log`.

## What was built

- **gm-core `privacy.rs`:**
  - `flatpak info --show-permissions`' `[Context]` section into six
    switches, with Moonlight's and Flatseal's real permissions as tests;
  - the switches into `flatpak override --user` arguments, and into
    permission-store entries (location: `EXACT`/`NONE` and a time;
    background: `yes`/`no`);
  - the Trash cleanup's rules both ways;
  - history ages; the list's count;
  - every line of words, including the sandbox note.
- **gm-system `privacy.rs`:**
  - Flatpak's permissions, overrides and `--reset`;
  - the permission store's `Lookup`, `SetPermission` and
    `DeletePermission` over the session bus;
  - GNOME's privacy keys through GSettings;
  - `recently-used.xbel` emptied and kept private (0600);
  - the rules file in `~/.config/user-tmpfiles.d/gimbal-trash.conf`;
  - whether geoclue is set up.
- **Settings → Privacy** (`privacy_page.rs`), after Accessibility, and
  `--privacy`:
  - **Sandboxed apps:** the note, then one row per Flatpak app saying what
    it uses. A row opens a dialog of six switches and **Back to the app's
    own permissions**. Each switch saves at once and the page reads the
    app again.
  - **History:** Remember recently used files (with how many), Keep them
    for (7 days, 30 days, Always), **Clear history…** after a question.
  - **Clean up automatically:** Empty the Trash automatically, and the
    age (7, 30 or 90 days). The note under the heading: "Temporary files are
    cleared by the system after 10 days."
  - **Location:** "Location services are on" and what uses them.
  - All of it is the person's own: no password.

## Different from the brief, or found while building

- **Turning "Remember" off also empties the list** the next time a GTK app
  starts: GTK 4 writes an empty `recently-used.xbel` when the setting is
  off (seen with Gimbal Text). The page's count catches up the next time
  it's shown.
- **Clear history keeps the file private.** The first build wrote it 0644
  (readable by everyone) where GTK keeps it 0600; now it's set back to
  0600, and the UI test checks it.
- **Temporary files:** systemd's own rule already clears `/tmp` after 10
  days (`q /tmp 1777 root root 10d`, step 0), so the page says so instead
  of having a switch.
- **A switch that reports its own state again** as the page sets it back
  (AdwSwitchRow, after a failed save) is no longer saved a second time.
  The handlers only save a real change. Found by the failure test.
- **Removing a Flathub app over SSH needs a password.** Flatpak's
  no-password rule is for the person at the screen. This only mattered for
  cleaning up the VM, which was done as root.

## Checks

- **[observed] `scripts/check.sh` passes** (`check.log`).
  - **gm-core: 265 (4 new):** permissions from real apps; switches to
    overrides and store entries; the Trash rules both ways; history and
    location words.
  - **UI: 154 (2 new):**
    - an app limited (camera off, an override), location allowed (a store
      entry) and put back, with the dialog and the row following, and the
      AI-off walk;
    - history off and on, keep 7 days, Clear history (and the file's
      0600);
    - the Trash cleanup at 30, then 7 days, then off;
    - location on and off;
    - a failed change saying so.
- **[observed] Step 0** (`step0-laptop.log`, `step0-vm.log`,
  `step0b-vm.log`):
  - Flatpak overrides took effect inside the sandbox and `--reset` removed
    them;
  - store entries were set and deleted as the user;
  - a `user-tmpfiles.d` rule removed an old trashed file and its
    `.trashinfo` and kept a new one;
  - systemd clears `/tmp` after 10 days.
- **[observed] The build VM** (a stage with this tree, autologin;
  screenshots in `screens/`):
  1. **The page** (`m18-1`): Flatseal "Uses none of these", nothing
     remembered, the Trash cleanup off, location on.
  2. **Flatseal's dialog** (`m18-2`, `m18-3s`, `vm-1-app.log`): Network,
     Your files and Location turned on.
     - The override file had `shared=network; filesystems=home;`.
     - Inside the sandbox the home folder was visible and `flathub.org`
       resolved.
     - The store had `['EXACT', '0']`.
  3. **Back to the app's own permissions** (`m18-4s`): no override file,
     the store entry gone; inside the sandbox the home folder was empty and
     there was no network.
  4. **History** (`vm-2-recent.log`, `m18-5c`, `m18-6c`):
     - with it on, opening a file in Gimbal Text added it;
     - turned off from the page, a new file wasn't added, and GTK emptied
       the list;
     - back on, a file was added again;
     - **Clear history** after its question left an empty list.
  5. **The Trash cleanup** (`vm-3-trash.log`, `m18-7c`): on wrote the rules
     (30 days), and systemd's `--cat-config` lists them. GNOME's keys went
     to true/30. Off removed the file, and the key went back to false.
  - **Afterwards** (`restore.log`):
    - the keys reset and the test files removed;
    - Flatseal and its runtime uninstalled (as root, after a second boot);
    - the test mouse unplugged;
    - the VM back on gimbal-nix `3d216e9` (its 0.26.0 system `d9wkqs3…`);
    - synced and powered off; SSH stopped answering.
- **Not checked:**
  - **Camera and sound switches inside a sandbox.** Flatseal has neither,
    and the VM has no camera. Step 0 checked `--nodevice=dri` the same
    way.
  - **An app actually asking for location through the portal.**
  - **"Keep them for 7 days"** removing older entries (GTK drops them; not
    waited for).
  - **The Trash being emptied by the daily timer at 30 days** (the rule
    itself was checked at 2 seconds in step 0).

## Real hardware (Kyle, on the laptop)

1. Privacy lists Moonlight: "Uses camera and devices, sound and microphone
   and network".
2. Turn something off in its dialog, and check Moonlight still streams
   (network) or not as expected; then Back to the app's own permissions.
3. History: Clear history, and the Trash cleanup on if wanted.
