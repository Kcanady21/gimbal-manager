# M27: Boot menu names

Built by Claude on Dec 8, 2026, after Kyle said "Build as written". BM2
(names when there's no record) and BM4 (the date's form) went in as the
brief wrote them. The brief is `../gimbal-manager-prompts/M27-boot-menu-names.md`.
Logs and screenshots are in `../gimbal-nix-prompts/m27-logs/`.

Version: Gimbal Manager 0.36.0, local and not released. gimbal-nix has a
local commit (the hook in `base.nix`). At release, relock only the
gimbal-manager input.

## What was built

- **gm-core `bootmenu.rs`:**
  - `rename(conf, generations, records, date)` works only inside the "boot
    entries start/end here" block, and only on these lines:
    - each `//Generation N` title becomes "Dec 8 09:00 · Firewall: LocalSend
      (home networks only)";
    - its `comment:` becomes "System 345 · Linux 7.3.6", plus " · Gimbal OS
      <rev>" when the record has one;
    - the `/+Gimbal OS generations` heading becomes "Earlier systems";
    - the top entry's comment becomes "System N in use · <what> · Linux …".
  - Entries already renamed are found again by "System N" in their
    comment, so running it twice gives the same file. A later record
    renames an entry that's already been renamed.
  - Xen entries, other profiles' groups and lines after the block are left
    alone.
  - `what()` uses History's words:
    - the origin for a go-back;
    - the last line without its full stop, plus "(+N more)" when there are
      several;
    - with no record: "First system" for number 1, otherwise "Changed
      outside Gimbal Manager".
  - `ascii()` keeps printable ASCII and `·`. Dashes, `…` and curly quotes
    are folded, any other character becomes `?`, and control characters
    go.
  - Titles are cut at 60 characters and comments at 100, ending in "...".
    A leading `/`, `+` or `#` in the words is dropped.
  - `apply()` writes the file through a temporary file, with fsync and a
    rename. A missing menu (the live ISO) does nothing.
- **`gimbal-client boot-names`:** `apply` on `/boot/limine/limine.conf`,
  the system profile and `/var/lib/gimbal/generations`. Dates read like
  "Dec 8 09:00", in the system's time zone.
- **gimbald:** after `write_record`, the same `apply` runs, from
  `Config.limine_conf` (`GIMBALD_LIMINE_CONF` in tests). The job's log
  says "The boot menu shows this system's name.", or "The boot menu keeps
  its numbers: …"; the job never fails over it.
- **gm-ui:** History → Earlier systems has the description "The boot menu
  shows these names too."
- **gimbal-nix `base.nix`:**
  ```
  boot.loader.limine.extraInstallCommands =
    "<gimbald package>/bin/gimbal-client boot-names || true"
  ```
  It's added only while gimbald is on and secure boot is off.

## Different from the brief

- **The separator is `·`, not ` - `.** The brief asked the builder to keep
  it if Limine draws it, and the VM showed it does. A title with `·`, `…`,
  `é`, curly quotes and `✓` drew `·` and `é` correctly. Curly quotes came
  out straight, `…` showed as a dot, and `✓` as `√`. So `…` and the rest
  are still folded (`m27-menu-renamed.png`).
- **The top entry's comment** is renamed only when nixpkgs' comment names
  its generation. nixpkgs leaves the number out when the system in use
  matches two entries, for example right after a go-back (345 and 348 are
  then the same system). That comment is left as nixpkgs wrote it.

## Checks

`scripts/check.sh` passes (`m27-logs/check.log`): gimbald 54, gm-core
322 (5 new), gm-system 48, UI 162, cargo deny. One earlier run failed
`a_prepare_builds_the_next_system_and_the_update_uses_it` with "Gimbal is
already making a change…". That's the known timing flake, also in
`m20-logs/check-run1-gimbald-flake.log`: the bus flush between "Finished"
and "not busy". It passed 8 times in a row on its own.

**Build VM** (a `#gimbal` stage; gimbal-manager `x0vh4wfg…-0.36.0`):

1. **Names** (`vm-1-names.log`):
   - the stage's own switch renamed the whole menu;
   - a change through gimbald (SetFirewall, LocalSend): its job log says
     "The boot menu shows this system's name.", and the menu shows "Dec 8
     09:00 · Firewall: LocalSend (home networks only)";
   - a hand `nixos-rebuild switch` with a VM-only change made System 346
     "Changed outside Gimbal Manager", and the other names stayed.
2. **Against nixpkgs' own file** (`vm-2-diff.log`, by running
   `limine-install.py` alone, then the hook):
   - same 99 lines;
   - only 12 titles, 13 comments and the heading differ;
   - the hook gives an identical file a second time.
3. **On screen** (`m27-menu-renamed.png`): the menu draws "Earlier systems"
   and dated names, with the bottom line "System 343 · Linux 7.3.6". The
   characters are as in "Different".
4. **Booting a renamed earlier entry** (System 343) started that system
   (`vm-3-boot-earlier.log`).
5. **Go back** to System 345 through gimbald: System 348's title shows
   what it went back to, "Firewall: LocalSend (home networks only)"
   (`vm-4-go-back.log`).
6. **Afterwards** (`vm-5-cleanup.log`): the VM is back on the release
   (`4bab494`, system `j07mnzdy…`).
   - The guest hung at the very end of powering off: no screen, SSH reset,
     ACPI ignored. The journal ended at "Unmounting /run/keys". QEMU was
     quit after the config had been synced.
   - It then booted cleanly on the release, with no failed units and no
     btrfs errors, and powered off normally.

**Not seen:**
- the laptop's menu (11 unrecorded systems);
- a menu with more than one profile;
- secure boot (the hook isn't added there).

**VM lessons:**
- To capture the menu: QEMU `screendump`, plus a `sendkey` to hold it.
- Wait on QEMU by PID: `pgrep -f qemu…` matched my own command again.
- The QEMU display can die during shutdown; `system_powerdown`, then
  `quit`.

## Released

Dec 8 as v0.36.0 (Kyle: "Release 0.36.0"):
- tag `v0.36.0` at `fc07115`;
- gimbal-nix main=stable=`08a5bda` (with `9ed3b63`), relocked
  (`m27-logs/relock.log`);
- `deploy-release.log`: the release build is the tested
  `x0vh4wfg…-gimbal-manager-0.36.0`; no failed units; the menu says
  "Earlier systems", and System 348's go-back still shows its words;
- `publish-cache-08a5bda.log`: gimbal-manager signed (`gimbal-cache-1`);
- the VM powered off normally.

Not on the laptop or the ISO yet (UPDATE-QUEUE.md).
