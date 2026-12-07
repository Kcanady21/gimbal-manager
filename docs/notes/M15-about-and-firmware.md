# M15: Settings → About & firmware

Built by Claude, Dec 7, 2026. Kyle: "Build as written" (AF3 and AF4 as
written). The brief is `../gimbal-manager-prompts/M15-about-and-firmware.md`.
Logs and screenshots are in `../gimbal-nix-prompts/m15-logs/`.

Version: Gimbal Manager 0.24.0, released Dec 7 (Kyle: "Release 0.24.0"): tag
`v0.24.0` at `1b4be92`; gimbal-nix main=stable=`5aecc11` (input bump only)
with `m15-logs/relock.log`, `deploy-release.log`, `publish-cache-5aecc11.log`.
gimbal-nix needed no other change (below).

## What was built

### gm-core

- **`about.rs`** (AF1):
  - **The model** from DMI: makers' names as people say them ("MSI",
    "ASUS", "Lenovo"); placeholders skipped ("To Be Filled By O.E.M.",
    "Default string"…); a desktop board's name when the product name is only
    its code ("MSI PRO X870-P WIFI" rather than "MS-7E47"); Lenovo's name
    from the version field.
  - **The BIOS** version and date in words.
  - **The processor** from `cpuinfo`: name without "(R)", "12-Core
    Processor" or "w/ Radeon…"; physical cores and threads.
  - **Memory** rounded to what's installed: a total within 15% under a
    usual size is that size (the Framework's 60.6 GiB is "64 GB").
  - **Graphics** from `lspci -mm` ("AMD Radeon 740M / 760M / 780M
    Graphics"; two of the same card show once with "(2)").
  - **Drives:** internal ones only, the system drive with its free space.
  - **Versions:** a store path's version, and `mango -v`'s; "NixOS 26.11
    (Zokor)" from `os-release`; the Gimbal OS line from the installed
    `flake.lock` (`sysupdate::parse_lock`).
  - **Copy details'** text.
- **`firmware.rs`** (AF2–AF6): fwupd's devices, releases and remotes as
  plain data, with fwupd 2.1.10's flag, problem and update-state values
  from its headers.
  - **What's listed:** updatable devices (including "updatable-hidden": a
    BIOS on battery), or everything named with Show all devices.
  - **What's offered:** fwupd's first upgrade; never a downgrade or a
    blocked version.
  - **In words:** the row's state, what an update needs, release notes from
    fwupd's markup to plain text, problems and errors, "Checked 20 minutes
    ago".
  - **Where the file comes from:** a local remote's file as it is; anything
    else only over https and with a checksum.
  - The Library's line, and the notification's "firmware for N devices".
- **`sysupdate::ready_text`** takes the firmware count: "Updates are ready:
  Gimbal OS, 2 apps and firmware for 1 device."

### gm-system

- **`about.rs`** reads it all as the user, off the main thread: DMI (never
  the serial files), `/proc`, `/sys/block`, the drive under `/`, `lspci`,
  `mango -v` and Noctalia's store path.
- **`firmware.rs`**: fwupd over D-Bus (GIO).
  - **Devices:** `GetDevices`, then `GetUpgrades` for each updatable device.
  - **Check now:** each enabled download remote's metadata and `.jcat` are
    downloaded over https and given to `UpdateMetadata` as two file
    descriptors. fwupd checks the signature.
  - **Update:** the file is downloaded and checked against the release's
    SHA-256 or SHA-1 (`appimage_update::download`), then given to `Install`
    as a file descriptor. Progress comes from fwupd's `Status` and
    `Percentage` signals. The download is deleted afterwards.
  - **`waiting()`** for the Library and the notification. It's empty when
    fwupd isn't there.

### Gimbal Manager

- **Settings → About**, last in the sidebar, and `--about`.
  - **This computer:** Name with "Change…" (opens Time & language), Model,
    BIOS, Processor, Memory, Graphics, Storage.
  - **Software:** Gimbal OS, Based on (NixOS), Kernel, Desktop (Mango and
    Noctalia), Gimbal Manager.
  - **Copy details**, which says "Copied" afterwards.
  - **Firmware:**
    - Check now, and one row per device: state, notes, what the update
      needs, and **Update** with progress at the top of the row.
    - A line saying how many updates there are and when the list was last
      checked.
    - "Restart to finish updating …" with **Restart now** (logind's Reboot,
      as Time & language's).
    - Show all devices.
- **The Library's Gimbal OS group** (AF4): "A firmware update is ready for
  Integrated Webcam™." with **Show**, which opens Settings → About.
- **`--notify-updates`** counts firmware too.

## Different from the brief, or found while building

- **A BIOS row** is in This computer and in Copy details. The brief left it
  to the firmware list, but people asking for help are asked for it.
- **Copy details leaves out the computer's name** as well as serial numbers.
  A bug report doesn't need it.
- **"Waiting for a restart" is fwupd's `UpdateState`**, not a problem bit.
  - After an install that needs a restart, fwupd 2.1.10 sets `UpdateState`
    to 4 and lists no upgrade. The first build said "Up to date" with no
    restart line (seen in the build VM, `vm-2-restart.log`).
  - The page now reads the state (pending or needs a restart).
  - A failed state adds "The last update didn't finish." This is
    unit-tested only: after the VM's restart, fwupd's history said Failed,
    but the live device didn't carry that state.
- **Check now when LVFS's list hasn't changed:** fwupd answers
  NothingToDo and keeps its file and time.
  - The first build showed that error as "This firmware is already
    installed."
  - It now counts as a check, as `fwupdmgr refresh` does, and the page
    remembers when it checked.
  - That time is kept only while Gimbal Manager is open. A fresh window
    shows fwupd's own time.
- **A local remote's file is used as it is.** The checksum check is for
  downloads only. In fwupd's own test remote, the listed checksum of
  `fakedevice124.cab` doesn't match the packaged file (`step0b-vm.log`).
  fwupd checks a local file's signature itself, as `fwupdmgr` does.
- **The drive under `/` comes from the mount's source device.** btrfs gives
  `/` a virtual device number, so the first build showed no free space in
  the VM. It was also checked read-only on Kyle's Ubuntu desktop, which is
  btrfs too.
- **Progress** shows in the row's subtitle and on a bar at the top of the
  row. The first build put the bar under the release notes, out of sight.
- **When only a restart is left,** the status line says "Nothing else to
  update." instead of "Everything is up to date."
- **The Library tab's badge** doesn't count firmware. Its Update all doesn't
  install firmware either.
- **No gimbal-nix change:**
  - On the laptop, fwupd picks Limine's ESP (`nvme0n1p1`) by itself.
  - `lspci` is on the system path.
  - The VM's test settings were a stage file, never committed.

## Checks

- **[observed] `scripts/check.sh` passes** (`check.log`).
  - **gm-core: 251 (23 new):**
    - model names from the Framework, Kyle's MSI desktop, an O.E.M.
      board, the VM, a Lenovo and a Dell;
    - the BIOS date; CPU names and cores; memory rounding; `lspci` names;
    - drives; versions; the software lines; Copy details;
    - fwupd's flags and what's listed; no downgrades; states and needs;
      release notes;
    - where the file comes from and its checksum; errors and progress;
    - "checked … ago"; the Library's and the notification's words.
  - **UI: 147 (4 new):**
    - the About groups, Copy details on the clipboard, "Change…", and the
      AI-off walk;
    - an update with progress, Show all devices, and Check now;
    - a refusal on battery, a device in use, an update that needs a
      restart, and Restart now;
    - fwupd not there; the Library's line and Show.
  - The first run failed only on `cargo fmt` (`check-first.log`).
- **[observed] Step 0, the laptop** (`step0-laptop.log`, read-only; serials
  removed):
  - Framework Laptop 13 (AMD Ryzen 7040Series): Ryzen 5 7640U, 64 GB,
    Radeon 760M, Crucial 1 TB. BIOS 03.20.
  - fwupd sees the System Firmware 0.0.3.20 = LVFS's newest. It's
    "updatable-hidden" with "require AC power" on battery.
  - Fingerprint sensor 01000334 is up to date. The touchpad, Secure Boot
    databases (KEK, db, dbx) and SSD are listed with no update.
  - `fwupdtool esp-list` picks `nvme0n1p1`.
- **[observed] Step 0, the VM** (`step0-vm.log`, `step0b-vm.log`):
  - fwupd's D-Bus API and polkit actions;
  - the test webcam with a local and an LVFS release;
  - an install over SSH fails with "Failed to obtain auth": SSH isn't the
    active session.
- **[observed] The build VM** (a VM-only stage: fwupd's test devices and
  test remote, autologin; screenshots in `screens/`):
  1. **The groups** (`m15-1`, `m15-8c`, `vm-5-details.log`): they match
     `hostnamectl`, DMI, `/proc`, `lsblk`, `df` and `lspci`, after the drive
     fix ("Drive vda, 86 GB (18 GB free)"). The keyring prompt came up and
     was cancelled.
  2. **Update, local test firmware** (`vm-1-install.log`, `m15-2`,
     `m15-4c`): the webcam went 1.2.2 → 1.2.4 with no password, from the
     session.
  3. **An update that needs a restart** (`vm-2-restart.log`, `m15-r1c`):
     the row and the restart line, then **Restart now** restarted the VM
     with no password (`vm-4-restart-now.log`: a new boot id).
  4. **Progress** (`vm-3-progress.log`): fwupd sent Status (unpacking,
     writing, verifying) and Percentage up to 100 during a page install.
     The install took under a second, so the bar wasn't caught on screen.
  5. **Copy details** (`vm-6-copy-check.log`, `m15-10c`): `wl-paste` gave
     the text. It was not pasted into Gimbal Text.
  6. **Check now** (`m15-11c` before the fix, `m15-12c` after): "Checked
     just now."
  7. **"Change…"** (`m15-13as`) opened Time & language.
  8. **The Library** (`m15-13bs`): the firmware line; Show opened About.
  9. **The notification** (`vm-7-library-notify.log`, `m15-14ds`): "Updates
     are ready: firmware for 1 device."
  10. **Update, downloaded from LVFS** (`vm-8-download.log`, `m15-15c`,
      `m15-16f2s`):
      - with the local test remote turned off, fwupd offered LVFS's copy of
        the test firmware;
      - the page downloaded it, checked it and installed it, with no
        password;
      - fwupd's history matched the file to LVFS's release by its SHA-256;
      - the download was deleted.
  - **Afterwards** (`restore.log`):
    - the test remote and results cleared, the leftover
      `fwupd-tests.conf` removed, the test mouse unplugged;
    - the VM back on gimbal-nix `0561fd2` (its earlier system `k0c7ff…`,
      0.23.0), fwupd with LVFS only;
    - synced and powered off; SSH stopped answering.
    - The VM's `~/.config/mango/pointer.conf` keeps the flat test-mouse
      rule.
- **Not checked:**
  - **A password for unsigned firmware.** Every install in the VM was
    trusted.
  - **A real refusal from fwupd** (on battery, in use). Those messages are
    tested against the stand-in only.
  - **Gimbal OS's line on an installed system.** The VM's `/etc/nixos` is
    the gimbal-nix repo, which has no `gimbal` input, so the line says "This
    system doesn't record which Gimbal OS it follows." The laptop's lock
    has the input (`df196ac`, Dec 6).

## Real hardware (Kyle, on the laptop)

1. Settings → About shows the Framework's model, BIOS 03.20, the Ryzen 5
   7640U, 64 GB, the Radeon 760M and the Crucial drive with its free space.
   Gimbal OS shows the date of the version the laptop follows.
2. Firmware lists the System firmware (BIOS) 0.0.3.20 and the fingerprint
   sensor, both up to date on Dec 7.
   - It also lists the touchpad, the Secure Boot databases and the SSD.
     Say if you'd rather they waited behind Show all devices.
   - On battery the BIOS says nothing until an update exists. Then it says
     "Plug in the charger to update this."
3. If an update ever appears for the BIOS, **Kyle decides** whether to
   install it, plugged in. It finishes at the next restart.
