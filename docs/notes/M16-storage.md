# M16: Settings → Storage

Built by Claude, Dec 7, 2026. Kyle: "Build as written" (ST3 and ST7 as
written). The brief is `../gimbal-manager-prompts/M16-storage.md`. Logs and
screenshots are in `../gimbal-nix-prompts/m16-logs/`.

Version: Gimbal Manager 0.25.0, released Dec 7 (Kyle: "Release 0.25.0"): tag
`v0.25.0` at `1a52323`; gimbal-nix main=stable=`485f81b` (the input bump, on
top of `bb25dc9`: `storage.nix` gives gimbald `GIMBALD_SNAPSHOTS_TOOL`, and
the snapshot tool's `free FOLDER --yes`), with `m16-logs/relock.log`,
`deploy-release.log`, `publish-cache-485f81b.log`.

## What was built

### gm-core: `storage.rs`

- **The drive:**
  - the parts and their order;
  - `du`'s numbers;
  - the bar's shares, scaled down if the parts add up to more than the
    drive uses;
  - "Other system files" (what no part measured);
  - "17 GB free of 85 GB".
- **Earlier systems** (ST2):
  - which generations go when keeping the newest N, never the one in use or
    the booted one;
  - "259 earlier systems, the oldest from Nov 28";
  - the question.
- **Unused system files** (ST4): `nix-store --gc`'s last line in bytes,
  "Up to 3.4 GB can be freed", "Freed 902 MB.".
- **Caches** (ST5):
  - names for known folders: Zen, Brave, Firefox, shader caches…;
  - "Rust build folder: PROJECT" for a Cargo `target`;
  - "Rust's downloaded crates";
  - Clear's question.
- **Home snapshots** (ST7): `space.json`, and `check.json`'s findings from
  the last week in the snapshot tool's own words; Free…'s question.
- **Flatpak** (ST8): `flatpak uninstall --unused`'s list (answered "n") and
  sizes from `flatpak list`.
- **`StorageState`**: everything the page shows. It is also the tests'
  stand-in.

### gimbald

Under a new polkit action, `io.github.kcanady21.gimbal.cleanup` (an
administrator, kept), as jobs with logs like the others:

- **`RemoveSystems(u keep)`**:
  - one `nix-env --delete-generations` call;
  - History's records and roots of the removed generations pruned (the
    same code as before every job, now `history::prune`);
  - the boot menu rewritten with `switch-to-configuration boot` of the
    system in use;
  - then a garbage collection.
- **`CollectGarbage()`**:
  - `nix-store --gc`; the thousands of "deleting" lines are counted, not
    logged one by one;
  - it reports **what the drive gained** (free space before and after),
    not Nix's own figure (below).
- **`FreeSnapshots(s folder)`**:
  - `gimbal-snapshots free FOLDER --yes`;
  - refused when snapshots are off or the folder has `..`;
  - the tool's last line is the message.

### gm-system: `storage.rs`

- `du -sb` under `nice -n 19 ionice -c 3`. Drives mounted below the folder
  are left out; btrfs subvolumes are counted.
- The drive's size and free space, and the journal's size.
- The unused store paths' NAR sizes.
- **The cache search:**
  - `~/.cache/*`, plus any folder with a `CACHEDIR.TAG`, 8 deep;
  - never inside Trash, `.snapshots`, other drives or symlinks.
- **Clear:** only inside home, never a link or home itself; everything but
  the tag file is deleted.
- **Trash:** `gio trash --empty`.
- **Downloads:** files over 100 MB.
- **Flatpak:** the unused list and its removal.

### Gimbal Manager: `storage_page.rs`

- **Settings → Storage,** after Drives, and `--storage`.
- **System drive:** the bar, then one row per part, each with its colour.
  Home snapshots show only where the snapshot tool runs; Other system files
  appears once everything is measured.
- **Free up space:**
  - Earlier systems with Remove… (a drop-down: keep the newest 3, 5 or 12);
  - Unused system files with Clean up;
  - Trash with Empty…;
  - Flatpak runtimes with Remove unused.
  - The last action's result shows under them.
- **The other groups:**
  - **Caches and build folders,** biggest first, each with Clear…. Folders
    under 10 MB are grouped as "Other caches".
  - **Big files in Downloads,** with Show in Files (the file manager's
    `ShowItems`).
  - **Home snapshots:** what they keep and the findings, with Free….
  - **Other drives,** each with a button to Settings → Drives.
- **Measuring:**
  - the drive, systems, snapshots, logs and other drives are read at once;
  - `du` and the cache search, the GC dry run, and Flatpak's list each run
    in the background;
  - "Measuring…" shows until each is done.
- **gimbald's jobs** run through the Library's job runner (its progress
  dialog). The page reads everything again afterwards.

### gimbal-nix (local, uncommitted until the release)

- `snapshots/gimbal_snapshots.py`: `free FOLDER --yes` skips the typed
  answer (`free_args`, tested).
- `storage.nix`: `systemd.services.gimbald.environment.GIMBALD_SNAPSHOTS_TOOL`
  when snapshots are on.

## Different from the brief, or found while building

- **"Other system files"** is a part the brief didn't have. In the VM,
  11–16 GB of the drive belonged to no part: the swap file, `/var`, `/root`
  and the like. Without it the bar stopped short of full. It is the drive's
  used space less the measured parts.
- **What a cleanup frees is the drive's gain,** not Nix's number. Nix
  counts files before btrfs's zstd compression:
  - RemoveSystems: Nix said "13.6 GiB freed"; the drive gained 10.3 GB.
  - CollectGarbage: Nix said "2.1 GiB"; the drive gained 902 MB.

  gimbald now reports free space after less before, and falls back to
  Nix's figure only when that can't be measured (and in its tests).
- **The estimate before Clean up says "Up to"**, not "About", for the same
  reason: the VM showed "2.5 GB" and gained 902 MB.
- **Flatpak's unused list** has no architecture. Flatpak 1.18.4 prints
  numbered `ID BRANCH r` lines. Sizes come from `flatpak list`, and a Locale
  extension has none.
- **Remove unused** asks no question. Unused runtimes are what Flatpak
  itself would remove after an app, and the Library's Flatpak removal
  already does it without asking.
- **Clear's question names the folder's path** ("Everything in
  ~/gm-src/target is deleted"). It first used the row's title, which read
  badly ("Everything in Rust build folder: gm-src is deleted").
- **Reopening the page clears the last action's line.**
- **The page scrolls back to the top** when it reads everything again after
  an action, because its rows are rebuilt. Not fixed.
- **History's records:** RemoveSystems removed the VM's 55 records, all of
  them for removed generations. The kept generations (255–266) had none,
  because the VM's stages switch with `nixos-rebuild`, not gimbald. On a
  computer that changes through Gimbal Manager, the newest systems' records
  stay.

## Checks

- **[observed] `scripts/check.sh` passes** (`check.log`).
  - **gimbald: 50 (3 new):**
    - RemoveSystems keeps the newest 12, the one in use and the booted one;
    - it makes one `nix-env` call, prunes History's records and roots of the
      removed ones and keeps the others;
    - it rewrites the boot menu once, collects garbage, and removes nothing
      when there's nothing to remove;
    - keeping 3 works too;
    - CollectGarbage reports what was freed and counts paths without logging
      each;
    - FreeSnapshots passes `--yes`, gives the tool's refusal in its words,
      and never sends `..`.
  - **gm-core: 258 (7 new):**
    - shares, the "Other" part, which systems go and the systems' words;
    - gc lines and words, caches by name, Clear's question;
    - Flatpak's list from the VM's real output, and snapshot findings.
  - **UI: 151 (4 new):**
    - the parts, systems, unused files, Trash, Flatpak, caches (biggest
      first, small ones grouped), downloads, snapshots, other drives, and
      the AI-off walk;
    - removing systems (12, then 3), cleaning up, and a refused job leaving
      everything as it was;
    - clearing a Rust build folder (the tag stays), a cache, a folder outside
      home refused, Empty Trash, Remove unused, Show in Files;
    - freeing snapshots, the Drives button, and no snapshot group without
      the tool.
  - The last run was on the final code, after the "Up to" wording.
  - **The snapshot tool:** 21 tests (1 new, `free_args`).
- **[observed] Step 0:**
  - the laptop, read-only (`step0-laptop.log`);
  - the VM (`step0-vm.log`): Nix's dry run as the user, Flatpak's polkit
    rule;
  - Flatpak's unused list (`step0b-flatpak.log`, after installing and
    removing Flatseal).
- **[observed] The build VM** (a stage with this tree and the gimbal-nix
  changes, autologin; screenshots in `screens/`):
  1. **The page** (`m16-2`): 48 GB system, 551 MB snapshots, 1.7 GB Flatpak,
     863 MB caches, 4.8 GB files, 520 MB logs, 11 GB other, "17 GB free of
     85 GB". "260 earlier systems, the oldest from Nov 28".
  2. **Remove earlier systems from the page** (`m16-3`, `m16-4`, `m16-5`):
     - the question said "249 earlier systems will be removed … the newest
       12";
     - polkit's prompt showed the new action's words, and I cancelled it;
     - the job said "Not allowed: the password wasn't given…" and nothing
       changed.
  3. **RemoveSystems(12) as root over D-Bus** (`vm-1-remove-systems.log`).
     The page's password can't be typed by me, so this ran as M9's checks
     did.
     - 261 systems went to 12 (255–266), including the one in use and the
       booted one.
     - Limine's menu lists those 12.
     - The store went from 48.2 to 33.6 GB; the drive's free space from 16.9
       to 27.2 GB.
     - It took 50 s. The message then said "Freed 15 GB." (Nix's figure),
       which led to the fix above.
  4. **The page after** (`m16-6`): "11 earlier systems, the oldest from Dec
     7", "Nothing to free right now".
  5. **Remove unused Flatpak runtimes from the page** (`vm-2-flatpak.log`,
     `m16-8`): five runtimes (2.1 GB), removed with no password; Flatpak
     lists nothing unused after. The page said "Freed 2.1 GB.".
  6. **Clear a Rust build folder** (`vm-3-clear-trash.log`, `m16-9`):
     `~/gm-src/target` went from 531 MB to 177 bytes, with `CACHEDIR.TAG`
     kept. The question's new words were checked on Nix's cache (`m16-14`)
     and cancelled.
  7. **Empty Trash** (`m16-11`): a 50 MB file trashed with `gio trash`; the
     page showed it and emptied it after the question (0 bytes, nothing
     listed).
  8. **FreeSnapshots as root** (`vm-4-free-snapshots.log`): a 30 MB folder,
     a snapshot holding it, then the folder deleted. gimbald ran the tool
     with `--yes`, and snapshot 91 went: "Deleted 1 snapshot. Snapshots now
     use 746.5 MB (was 776.6 MB).".
  9. **CollectGarbage as root** (`vm-5-collect-garbage.log`): Nix said 2.1
     GiB; the message said "Freed 902 MB.", which matches `df`.
  10. **Show in Files** (`m16-13`): Gimbal Files opened Downloads with
      `big-test.iso` selected.
  - **Afterwards** (`restore.log`):
    - the test files and the test mouse removed (the Flatpak runtimes,
      snapshot and build folder were test material and stay gone);
    - the VM back on gimbal-nix `5aecc11` (its 0.24.0 system `zhvnsv…`),
      with no failed units and 27 GB free (17 GB before);
    - synced and powered off; SSH stopped answering;
    - its 12 kept systems stay; that was the point of the check.
- **Not checked:**
  - **The page's own jobs with a password typed in.** The VM's polkit
    prompt was reached and cancelled; the jobs themselves ran as root over
    D-Bus.
  - **Free… on a finding in the page.** The VM's snapshot tool had no
    findings, so the button didn't appear there. The job ran as root
    (step 8), and the UI path is covered by the tests.
  - **Other drives** (the VM has none) and **user-installation Flatpaks**.
  - **A big home.** `du` of a large home folder may take a while; it runs
    under nice/ionice in the background.

## Real hardware (Kyle, on the laptop)

1. **Storage shows the parts.** Gimbal OS and apps should be about 9 GB,
   caches about 1.1 GB (Zen and Brave).
2. **Earlier systems** says 11 or so. Remove… keeping 12 removes nothing
   yet.
3. **Flatpak** may list the older GL.default runtime as unused.
4. **Big downloads:** Show in Files opens Gimbal Files on the file.
