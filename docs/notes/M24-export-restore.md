# M24: Export & restore

Built by Claude, Dec 7, 2026. Kyle: "Build as written", with his answers
to the brief: **ER2** the restore happens in Gimbal Manager after the first
login (not the installer), **ER7** the export's password is off by default.
He isn't bringing his Ubuntu desktop over; it was only step 0's sample of
another Linux's home. The brief is
`../gimbal-manager-prompts/M24-export-restore.md`. Logs and screenshots
are in `../gimbal-nix-prompts/m24-logs/`.

The brief asked for three notes (M24a, M24b, M24c); the three parts ship
together and share their checks, so they're in this one file.

Version: Gimbal Manager 0.33.0, released Dec 7 (Kyle: "Release 0.33.0"):
- tag `v0.33.0` at `62f2204`;
- gimbal-nix main=stable=`e174fc2` (with `f2ef745`: age), and
  `m24-logs/relock.log`, `deploy-release.log` and
  `publish-cache-e174fc2.log` (gimbal-manager signed). The release build is
  the same store path the last VM checks used
  (`xfnvishy…-gimbal-manager-0.33.0`).

## What was built

### M24a: the export

- **gm-core `export.rs`:** the export's form (`manifest.json`, `choices/`,
  `apps/`, `flatpaks.json`, `home.tar.zst` or `home.tar.zst.age`,
  `SHA256SUMS`), the choice files it takes (`apps`, `keyboard`, `power`,
  `computer`, `sharing`, `drives`; never `configuration.nix`, the hardware
  file, the flake, `users.json` or `kernel-skip.json`), what's always left
  out (ER5), FAT's pieces, the folder name, the space line, apps that keep
  files open, the password note.
- **gm-system `export.rs`:**
  - **the walk:** the home folder by ER5's rules (caches, the Trash,
    Flatpak's app folder, Nix's and Home Manager's files, links into the
    store, sockets and pipes, other mounts inside home; nested btrfs
    subvolumes are walked). Directories are listed too, so empty folders
    and their modes travel. Files that can't be opened are skipped and
    counted;
  - **the run:** `tar` (from the walk's list, xattrs and ACLs, numeric
    owners) → `zstd -T0 -3` → with a password, `age -e -j batchpass`
    (age 1.3's plugin; the password reaches it on an inherited pipe,
    `AGE_PASSPHRASE_FD`, never argv, the environment or a file) → one file,
    or 4,000 MiB pieces on FAT. Each file's SHA-256 is computed as it's
    written. Cancel removes the half-written folder;
  - the imported apps' files found in the store with `nix-store
    --print-fixed-path`; the Flatpak list and both installations' remotes.
- **The page**, Settings → Export & restore (after Storage; `--export`):
  **Export…** → the drive (udisks' mounted drives that aren't the system's,
  or Choose a folder…) → the folders with sizes (visible folders one by
  one, "Settings and hidden files" together, all on) → apps to close for a
  clean copy (from Mango's client list) → **Protect with a password** (off)
  → the space line → Export, with progress and Stop. Loose files at the
  top of home are one row ("Files at the top of your home folder"); an
  empty folder says "Empty".

### M24b: the restore

- **gm-core `restore.rs`:** another Linux's clashing settings (KDE, Xfce,
  Cinnamon, GNOME Shell, niri, Hyprland, Sway, i3, waybar, Mango, Noctalia,
  dconf, GTK's `settings.ini`/`gtk.css`, `mimeapps.list`…), autostart
  entries and user units whose programs aren't on this system (and their
  `.wants` links), Gimbal's built-in Flatpak ids and their profile moves,
  the restart's order, `pending` and `report.json`, the `apps.json` and
  `drives.json` merges, Debian's hand-installed apps with a desktop entry.
- **gimbald `RestoreChoices(a{sh} choices, ah apps)`** (polkit
  `io.github.kcanady21.gimbal.restore`, auth_admin_keep): the choice files
  and imported apps' files as file descriptors; each checked as its own
  setter checks it; `.deb` files and AppImages matched to their entries by
  SHA-256 and added to the store with GC roots; `apps.json` merged (this
  system's entries kept, recipes set up for the caller); `drives.json`
  only connected drives, for the caller, on free mount points; one
  rebuild; everything (files and roots) put back on a failure.
- **gm-system `restore.rs`:** exports on mounted drives (top level and one
  folder down); home folders on other drives' partitions (`home/*`,
  `@home/*`, `@/home/*`, a `/home` partition), whether it's Gimbal OS or
  another Linux, readable or not; the old system's Flatpak apps (with
  their origin from `active/deploy`) and remotes, and its Debian apps;
  staging (`zstd -d | tar -x`, or `tar | tar` from a drive) into
  `~/.local/share/gimbal-restore/staged/`; setting aside; moving bundled
  apps' profiles; a read-only mount through udisks.
- **The page:** **Restore…** → exports found and home folders on drives
  already open; **Look on other drives** mounts the others read-only →
  the password (an export with one; checked before anything) → the
  folders → "Also brought over" (Gimbal's settings, imported apps, Flatpak
  apps installed again, the old desktop's settings set aside) → Restore:
  Gimbal's settings through gimbald (its usual progress dialog), Flatpak
  apps from their remote, then the staging → **Restart to finish** (Restart
  now, Later).

### M24c: the restart and the report

- **`gimbal-client finish-restore`:** each staged path goes in place (one
  level inside `.config`, `.config/autostart`, `.config/systemd/user` and
  its `.wants` folders, `.local`, `.local/share`, `.local/state`, `.var`
  and `.var/app`), what was there goes to `replaced/`, `report.json` is
  written, and a one-time autostart entry opens the page after login. A
  path that can't be put in place (what's there can't be moved aside) is
  listed in the report and its copy kept; the rest goes on. It refuses to
  run while the person's own systemd is up.
- **gimbald's NixOS module:** `gimbal-restore-<user>` for each normal user,
  as that user, `Before=` Home Manager's unit, logind, user sessions and the
  login screen, only when `pending` exists; `restartIfChanged = false`.
- **The page:** a waiting restore (Restart now, Cancel the restore); after
  the restart, **What your restore brought over**: what Gimbal's settings
  and the Flatpak apps came to, profiles moved, **Set aside from your old
  desktop** and **Replaced on this computer (kept)** each with **Put
  back**, **Couldn't be put in place**, what wasn't brought, the old system's apps to look for in the
  Store, a changed username, the keyring note, **Clear restore files**.

## Different from the brief, or found while building

- **The password uses the `age` program, not its Rust library.** The
  library (age 0.11.5) brings two unmaintained crates (`basic-toml`,
  `proc-macro-error2`) and `curve25519-dalek` with an open advisory, so
  `cargo deny` refuses it; I didn't loosen the deny rules. age 1.3.2's
  `age-plugin-batchpass` takes the password on a file descriptor (read in
  the build VM, `m24-logs/age-batchpass.log`). gimbal-nix installs `age`
  (the brief's ER14 planned that anyway). A wrong password is caught from
  the first 4 KB ("incorrect passphrase"), before any copying.
- **`users.json` isn't exported:** it's other people and automatic login,
  and other people's homes aren't brought. So `RestoreChoices` takes
  `apps`, `keyboard`, `power`, `computer`, `sharing` and `drives` only.
- **Found in the build VM and fixed:**
  - **The space check wanted 1 GB to spare,** so a 241 MB export was
    refused on a stick with 1.1 GB free. It's now 5 % to spare, at least
    50 MB;
  - **`.config/autostart` and `.config/systemd` were replaced whole,** which
    would move the new system's own startup entries and user units aside.
    They're now merged entry by entry;
  - **a folder that can't be moved aside stopped the restart:** `~/Stick`,
    an empty root-owned mount-point folder from an old Drives test.
    Drives' mount points inside home are root-owned on real systems too.
    Now it's listed under "Couldn't be put in place" with its copy kept,
    and everything else goes in (the first start had stopped after 46 of
    89 items; the fixed one did the rest);
  - **loose files at the top of home** were one row each (the VM home has
    19), now one row together; empty folders say "Empty";
  - **the done page's icon** (`emblem-ok-symbolic`) isn't in the icon
    theme; it's `object-select-symbolic` now.
- **Gimbal Manager doesn't wait for the drive to be safe to remove,** and
  doesn't unmount it; Files does that, as for any copy.
- **The restore's own progress dialog** sits over gimbald's usual one
  while Gimbal's settings are rebuilt, then takes over again.

## Checks

- **[observed] `scripts/check.sh` passes** (`check.log`): fmt, clippy
  `-D warnings`, gimbald 53, gm-core 300, gm-system 47 + 4, the UI 160
  (headless), the release build, `cargo deny` (advisories ok once the age
  library was gone).
  - gm-core: the export's form, what's left out, pieces, sums, space,
    another Linux's clashing settings, programs of entries, the restart's
    order (`is_split`), the `apps.json` and `drives.json` merges, Debian's
    apps, pending and the report;
  - gm-system (`tests/export_restore.rs`, real `tar` and `zstd`): an
    export of a fixture home (links, modes, empty folders, a link into the
    store and a socket left out) staged back and compared; a damaged piece
    stops it; the swap with a folder that can't be moved; Put back; Clear;
    another Linux's home (`@home` beside `@`) with KDE, niri, Mango,
    autostart, a user unit and its `.wants` link set aside, a Flatpak Zen
    profile moved, Discord's Flatpak and GIMP found. **The password test
    skips** where `age-plugin-batchpass` isn't installed (this Ubuntu
    desktop); the build VM covers it;
  - gimbald (`tests/session.rs`, private bus, fake rebuild):
    `RestoreChoices` merges, adds the `.deb` by its hash with a GC root,
    sets the recipe up for the caller, keeps a connected drive and leaves
    one out, one rebuild; a failing rebuild puts every file and root back;
    a file name Gimbal doesn't know is refused;
  - the UI: Export… to a stand-in drive (a mismatched password blocks it),
    Restore… from that export (gimbald's stand-in gets the files), the
    waiting restore, Restore… refused while one waits, the report after
    `finish-restore`, Clear restore files; the AI-off walk.
- **[observed] The build VM** (gimbal-manager from this tree, gimbal-nix
  with `age`, a VM-only polkit rule for `gimbal.restore`; logs `vm-*.log`,
  screenshots `screens/m24-*`):
  1. **Export** to a hot-plugged FAT32 stick mounted by udisks as kyle:
     listed as "GIMBALUSB, 1.1 GB free"; folders with sizes, three big
     ones switched off; the password on; 241 MB in about 20 s.
     `SHA256SUMS` all OK, one piece `home.tar.zst.age.000` with age's
     scrypt header, the imported `.deb` in `apps/`, Flatseal (`--user`)
     in `flatpaks.json`, the three folders under `leftOut`
     (`vm-1-export.log`, `m24-2`…`m24-11`).
  2. **Another Linux:** a made-up Ubuntu disk (`home/alex`, `var/lib/dpkg`,
     a Flatpak in `var/lib/flatpak`) plugged in; **Look on other drives**
     mounted it read-only through udisks and found "alex's home folder on
     QEMU QEMU HARDDISK (another Linux)". Restore staged it: 11 settings
     set aside (KDE, niri, Mango, Noctalia, dconf, GTK's `settings.ini`,
     `mimeapps.list`, Ubuntu's autostart entry, the unit and its link),
     bookmarks and an `sh` autostart entry kept, Zen's Flatpak profile
     moved to `~/.config/zen`, GIMP and Inkscape listed, the username
     change noted; **Cancel the restore** left home unchanged
     (`vm-2-other-linux.log`, `m24-12`…`m24-17`).
  3. **Restore from the protected export** after removing files, Flatseal,
     the imported app and its store copy: a wrong password refused ("That
     password doesn't open this export."); the right one opened it; "Also
     brought over" listed Gimbal's settings, the imported app and Flatseal;
     gimbald re-added the `.deb` from the export (store path, GC root,
     `apps.json`, one rebuild, `m24 hello` runs), Flatseal installed again
     in the system installation, 251 MB staged (`vm-4-restore.log`).
  4. **The restart:** `gimbal-restore-kyle` ran at 6.08 s, before Home
     Manager (6.16 s), logind (6.17 s) and greetd (6.59 s). Files, Zen's
     profile, the SSH key (600) and Flatseal's data came back; Home
     Manager's links were put back beside the restored files. The first
     start stopped at `~/Stick` (fixed above); the next start finished:
     88 items, 1 couldn't be put in place. **Gimbal Manager opened by
     itself on the report** after login (`vm-5-restart.log`, `m24-27`,
     `m24-29`, `m24-38`).
  5. **Put back** swapped Ghostty's settings with the replaced copy;
     **Clear restore files** removed the restore folder and the one-time
     entry (`vm-6-put-back.log`, `m24-41`…`m24-43`).
  6. **Afterwards:** test files, Flatseal and its runtimes, the Flathub
     user remote and the imported app's GC root removed; Zen's
     `profiles.ini` (overwritten by the test) put back from snapshot 99;
     the VM back on gimbal-nix `2a0134b`, powered off after `sync`, SSH
     refused (`vm-7-cleanup.log`, `restore.log`).
- **Seen in the VM, not explained:** after the restore's rebuild the VM's
  screen stopped updating (Mango answered `mmsg` but drew nothing new; a
  kernel worker sat in D state) until the restart. The restore itself
  finished. Earlier switches in the same session didn't do this. Watch for
  it on the laptop; Restart now follows anyway.
- **Not checked:**
  - **an export over 4 GiB on FAT** (pieces were checked with small sizes
    in the tests, and one piece in the VM);
  - **a different login password** than the old system's (the keyring
    note);
  - **an encrypted old drive** (it's unlocked in Files first);
  - **another Gimbal OS on a second drive** (its choices from its
    `/etc/nixos` and `.deb` files from its store; covered by code, not run);
  - **real other distributions** beyond the made-up Ubuntu disk; Kyle isn't
    bringing this desktop over.

## Real hardware (Kyle, on the laptop)

1. **Export** the laptop to a USB drive (Settings → Export & restore →
   Export…). Try it once with a password.
2. **Restore it** on a fresh install (the laptop after a reinstall, or
   another drive): Restore…, then Restart now. Check Zen, Brave (the
   `.deb`), Moonlight (Flatpak), the keyring (same password as before) and
   your SSH key.
