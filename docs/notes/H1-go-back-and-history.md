# H1: going back to an earlier system, and the history

Built by Claude, Dec 6, 2026. Kyle said "Build as written" after answering
H3, H7, H8 and H12. The brief is
`../gimbal-manager-prompts/H1-go-back-and-history.md`. Logs are in
`../gimbal-nix-prompts/h1-logs/`.

Versions: Gimbal Manager 0.12.0 (local). gimbal-nix `661e22b` (local); its
input bump comes at release.

## What was built

### gm-core: `generations.rs`

- **Generations.** Listed from the profile's `system-N-link`s, with the one
  in use.
- **Records.** The record format, and reading the records.
- **The origin** of a go-back: the system it really uses, followed through
  chains of go-backs.
- **"Previous".** The newest older generation with a different system. It
  counts a go-back as its origin, so going back twice goes further back.
- **The boot-menu case (H4).** The computer was started on an older
  generation, and nothing has switched since.
- **Imports.** The ids an `apps.json` builds from, and each one's store
  file name.
- **Pruning**, what a go-back undoes, and the line it records.
- **Reading a lock.** The Gimbal OS rev from `flake.lock`.

### gimbald: `history.rs`

- **A record after every job that switched (H1).**
  - Where: `/var/lib/gimbal/generations/N/`.
  - What it holds: `record.json` (what, when, who, the rev, the history
    commit), plus copies of `flake.lock`, `apps.json` and `kernel-skip.json`.
  - Each import gets a GC root, `gcroots/gimbal/generations/N/<id>` (H2).
  - When the system didn't change:
    - an install or remove adds its line to the record;
    - Apply and Update add nothing.
  - Records and roots of generations that are gone go at the next job.
- **`GoBack(N)` (H3), behind polkit `…gimbal.go-back`.**
  1. `nix-env --set` makes a new generation with N's system.
  2. Its `switch-to-configuration switch` runs through `systemd-run`, the
     way `nixos-rebuild` runs it.
  3. N's three files are put back.
  4. Each import's own GC root follows (see "Found while building").
  - If the switch fails: the profile goes back, the new generation is
    deleted, and the old system's `switch-to-configuration boot` makes it
    the boot default again.
  - A target with no record: the system is switched, the folder is left
    as it is, and the message says so.
  - A different kernel or initrd adds "Restart to finish going back…"
    (H10).
- **The history (H5, H6, H8).**
  - A bare repo, `/var/lib/gimbal/history.git`, with work tree `/etc/nixos`.
    The folder never gets a `.git`.
  - Committed as "Gimbal <gimbal@localhost>":
    - hand edits first, as "Changes made outside Gimbal Manager";
    - then each job's result, with "Asked by USER".
  - `SetHistory(on)` makes the repo with `--shared=0644`, so the user can
    read it. Off removes `history-on` and keeps the repo.
  - `DeleteHistory()` works only while history is off.
  - Both are behind polkit `…gimbal.history`.
- **`nix/gimbald.nix`:** `systemd-run` is on gimbald's path, and the VM test
  checks the two new actions.

### gimbal-client

- `back`: goes back to the previous system, and first prints what that
  undoes.
- `back --list`: the systems, newest first, with what made each one.
- `back NUMBER`: goes back to that system.

### gm-ui

- **Settings → History (`history_page.rs`)**, after Displays in the
  sidebar. It has three groups:
  1. **The boot case:** "You started an older system from the boot menu
     (DATE)." with **Keep this system** and **Not now**. Not now lasts until
     the next boot, by boot id. **Restart now** shows when the running
     Linux differs.
  2. **Go back to an earlier system:**
     - "Previous system" with the date and what made it, and **Go back…**.
       It asks first, listing what it undoes, and warns about an unrecorded
       system;
     - **Earlier systems**: a pushed page listing every generation. The one
       in use is marked "In use", the others have **Go back to this…**, and
       **Changes** opens the history diff where there is one.
  3. **Change history:** the switch, the saved changes (each opens its
     diff, read-only and coloured), and **Delete the history…** when off. It
     asks first: "This deletes N saved changes. It can't be undone."
- **Jobs.** They run through the Library's progress dialog. The outcome is
  shown on the History page and in a toast, never as the Library's note.
  The Library has no go-back widget, and a UI test checks that.
- **New commands.**
  - `--history`, and `app.history` for an open window.
  - `--check-boot` sends one notification per boot when H4 holds:
    "You started an older system", with **Open History**.

### gimbal-nix

- **`gimbal back [--list | NUMBER]`.**
- **The `gimbal-check-boot` user service:** with the graphical session,
  restarted on failure while the notification server comes up.

## Different from the brief, or found while building

- **The Library gets nothing.** All of H7 is in Settings → History (Kyle,
  Dec 6).
- **Import roots follow a go-back** (found in the build VM).
  - The problem: going back to a system with an import didn't restore the
    import's own GC root. Only the old generation's root held its file, so
    the weekly cleanup of that generation would have removed a file the
    new `apps.json` builds from.
  - Now: after the files are put back, each import gets its own root again,
    and the own roots of imports the restored system doesn't have are
    dropped. The newer generation's roots keep those for its 14 days.
  - A record whose app has no own root finds the file through any
    generation's root that matches the name in `apps.json`.
  - Side effect: stray roots in `gcroots/gimbal/` for apps not in
    `apps.json` are removed by a go-back. The VM had three left from
    earlier tests.
- **A go-back to a go-back** is named after the system it really uses: its
  origin's date and what made it. Without that, messages nested
  ("after: Went back … (after: …)"). Found in the VM.
- **Apply's record** says "Applied changes to the system's configuration."
  rather than its job message, "The system is up to date with its
  configuration." Found in the VM.
- **`gimbal back --list | head`** panicked on the closed pipe. It now
  stops quietly. Found in the VM.
- **`systemd-run`** also passes `NIXOS_NO_CHECK`, as nixos-rebuild 26.11
  does. It uses `--pipe`, which every systemd has.
- **Going forward** (to a newer generation from Earlier systems or
  `gimbal back N`) also reads "Went back to the system from …".
- **Going back brings back that system's Gimbal Manager and gimbald too.**
  A go-back to a system from before 0.12.0 has no Settings → History and no
  `gimbal back`. That's expected (H3), and the boot menu still works from
  there. Seen in the VM when `gimbal back` picked an unrecorded system.

## Checks

- **[observed] `scripts/check.sh` passes** (`h1-logs/check.log`).
  - **gm-core: 141.** New: listing, previous and origin, the boot-menu
    cases, import ids and file names, pruning, the go-back line and what it
    undoes, the record and lock.
  - **gimbald: 36**, 7 new. Run against a fake profile, `nix-env` and
    systems:
    - records and appending;
    - a go-back and forward again;
    - a failed switch puts everything back;
    - an unrecorded target leaves the folder alone;
    - the restart notice;
    - import roots kept, followed and pruned;
    - the history: hand edit, then job, a failure saves nothing, off, on
      and delete;
    - no records without a profile.
  - **gm-system: 33.**
  - **UI: 89**, 6 new:
    - previous with Cancel and Go back, and its dialog text;
    - Earlier systems, with an unrecorded system's warning;
    - the boot case with Not now (per boot id) and Keep;
    - Restart now;
    - the history list, its diff, off, Delete and on;
    - `--check-boot` once per boot;
    - the Library has no go-back widget.

    The AI-off walk passes with the page in it.
- **[observed] The build VM.** An installed-style `/etc/nixos` built from
  this tree. The VM-only parts, all removed afterwards
  (`deploy-normal.log`): a polkit rule for kyle, autologin, and one edit of
  Limine's `default_entry`.
  1. **Going back** (`vm-1-install-go-back.log`,
     `vm-1b-recorded-go-back.log`).
     - Installs recorded generations 115 (cowsay) and 116 (sl).
     - `gimbal back` went to 115 in 2.7 s: `sl` gone, `apps.json` equal to
       115's copy. A rebuild afterwards changed nothing.
     - `gimbal back 116` brought `sl` back.
     - A go-back to an unrecorded system said so and left the folder
       alone.
  2. **Imports (H2)** (`vm-3-deb-roots.log`, `vm-3c-roots-after-fix.log`).
     - Minecraft Launcher was imported, then removed.
     - `nix-store --delete` of its `.deb` was refused while generation 119's
       root held it.
     - After the fix: going back to the system with it restored its own
       root.
  3. **The boot menu (H4, H12)** (`vm-4-boot-menu.log`, `screens/`).
     - Started on generation 131 while the profile was at 132.
     - `gimbal-check-boot` sent "You started an older system…" with
       **Open History**. It succeeded on its restart, once the notification
       server was up.
     - Settings → History showed "You started an older system from the
       boot menu (Dec 6, 08:37)." with Not now and Keep this system.
     - Keep (`GoBack(131)`) made 133 with 131's system and the boot
       default. After a reboot with no choice made, it started 131's system,
       and the check said nothing.
  4. **The history (H5, H6, H8)** (`vm-5-history.log`, `screens/`).
     - On: "History turned on".
     - A hand edit to `configuration.nix`, then a job: "Changes made outside
       Gimbal Manager", then "Installed figlet… Asked by kyle.", whose id is
       in the record.
     - A failed job saved nothing. Off kept both changes; on again
       continued.
     - kyle reads the repo with `safe.directory` for the one call. The page
       lists the changes.
     - `/etc/nixos` never had a `.git`.
- **Not checked in the VM.**
  - The Restart notice across a real kernel change: the session and UI
    tests cover it.
  - Clicking in the session: no input injection. The UI tests cover the
    buttons and dialogs; the VM used the same gimbald calls.
  - A real text console: `gimbal back` ran over SSH, which is the same
    command.
- **The keyring prompt** in the screenshots comes from the VM-only
  autologin, not from this work.

## Release

- **Released** as v0.12.0 (`ebbe3c4`, Kyle: "Release 0.12.0").
- **gimbal-nix:** main = stable = `5784ef6` (`661e22b`'s `gimbal back` and
  the boot-check service, plus the input bump).
- **Build VM** (`h1-logs/deploy-5784ef6.log`): runs gimbal-manager-0.12.0,
  the same store path as the VM checks. Both new polkit actions, gimbald's
  24 methods, the `gimbal-check-boot` user unit and `gimbal back` are
  there.
- **Package cache:** refreshed (`publish-cache-5784ef6.log`). The signed
  narinfo for `kil0ivgk…-gimbal-manager-0.12.0` was checked.

## Real hardware (Kyle, on the laptop)

1. **Go back from the app.** Install something small, then Settings →
   History → Go back….
2. **Go back from the boot menu.** Restart, pick the second "Generation"
   in the boot menu, use the notification's Open History, then Keep this
   system. Restart again: it should start that system.
3. **The history.** Turn it on, install and remove something, and look at
   the saved changes.

The laptop's systems from before 0.12.0 have no record, so going back to
one of them warns that the newer apps will come back (H3).
