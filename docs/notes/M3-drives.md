# M3: Settings → Drives

Built by Claude, Dec 6, 2026 (Kyle: "Build as written"). The brief is
`../gimbal-manager-prompts/M3-drives.md`, with Kyle's answers: encrypted
data drives unlock at start with a boot-screen prompt; no key files; the
password isn't remembered; no BitLocker; no network shares; GNOME Disks
stays separate. Logs are in `../gimbal-nix-prompts/m3-logs/`.

Versions: Gimbal Manager 0.13.0 (local). gimbal-nix `drives.nix` and the
flake's `drivesFile` (local); the input bump comes at release.

## What was built

### gm-core: `drives.rs`

- **`drives.json`** (schema 1).
- **Mount options (DR2, DR6):**
  - `nofail`, a 5 s device timeout, automount on first use, `x-gvfs-show`
    and `x-gvfs-name`;
  - `uid`, `gid` and `umask` for NTFS (the kernel's `ntfs3`), exFAT and
    FAT.
- **The crypttab line** for an encrypted drive (DR9).
- **Folder rules (DR5):** `/mnt/LABEL` by default, and only `/mnt`,
  `/media` or the home folder (not hidden folders, plain names).
- **Which partitions are the system's:**
  - mounted at a system place;
  - swap;
  - the system disk's LUKS;
  - no filesystem.
- **Grouping** by disk.
- **Each partition's state:** mounted at start, locked, open in Files,
  mounted by the system's own configuration, or not mounted.
- **The top-folder rule (DR6):** an empty, root-owned top folder becomes
  the user's; files of another account give a warning and never a bulk
  owner change.
- **Plain words** for `ntfs-3g.probe`'s statuses and `mount`'s errors.

### gimbald: `drives.rs`

- **`AddDrive(uuid, mount_point, read_only, password)`** and
  **`RemoveDrive(uuid)`**, behind polkit `…gimbal.drives`. The account comes
  from the bus.
- **The try comes first (DR4):**
  1. An encrypted drive is unlocked with the password on `cryptsetup`'s
     standard input, never on a command line or in a log.
  2. NTFS is asked `ntfs-3g.probe --readwrite`, which catches a hibernated
     Windows.
  3. The drive is mounted once at gimbald's own place: read-write for a
     Linux filesystem (for the top folder), read-only otherwise.
  4. It's unmounted and locked again.
- **Only then** is `drives.json` written and the system rebuilt. The
  encrypted drive is unlocked under its own name, and the folder is opened
  to check it mounts. If the rebuild or that check fails, `drives.json` is
  put back and rebuilt.
- **H1:** `drives.json` is one of the files a record keeps, and going back
  puts it back (DR7).
- **`run::with_input`** gives standard input to a command, and the result
  now carries the exit status.

### gm-system

- **`udisks.rs`:** the block devices from udisks2's ObjectManager, as the
  user; Unmount, Lock and Unlock as the user.
- **`examples/gm-drives`:** lists what the page would show (read-only).

### gm-ui: `drives_page.rs`

- **Settings → Drives**, between Displays and History, and `--drives`.
- **The list:** grouped by disk; a "Not connected" group with **Stop
  mounting it**; **Open Disks** at the bottom.
- **A drive's page:** **Mount at start**, **Folder**, **Read-only**, the
  password (an encrypted drive's first setup), **Apply**, **Open in
  Files**, **Unlock now**, and notes (removable, encrypted, BitLocker,
  mounted by the system's configuration).
- **Before AddDrive,** a drive open in Files is unmounted (and an unlocked
  one locked) through udisks.
- **The password** is read into a `Secret` that never prints in debug
  output, and the field is cleared.
- **Jobs** run through the Library's progress dialog.

### gimbal-nix

- **`drives.nix`:**
  - `fileSystems` from `drivesFile`;
  - `environment.etc.crypttab` for encrypted entries;
  - `boot.supportedFilesystems` with ntfs, exfat and xfs.
- **`mkInstalledSystem`** passes `drivesFile` (`drives.json` beside
  `configuration.nix`).
- **gimbald's module** adds `cryptsetup` and `ntfs3g` to its path. The VM
  test checks the new polkit action.

## Different from the brief, or found while building

- **No `nofail` in the crypttab line** (found in the build VM).
  - The problem: with it, systemd doesn't wait for the password at all.
    The start went to the desktop with the question unanswered and nothing
    on screen showing it.
  - Without it, the unlock is a hard step of `cryptsetup.target`, which
    the start only *wants*. So the start waits for the password, and a
    failure still never stops it:
    - three wrong tries: the start went on, the other drives mounted, and
      systemd said "degraded";
    - the drive unplugged: the start went on after the 5 s device timeout,
      with no failed units.
  - The mount line keeps `nofail`.
- **Skipping the question.** Enter with no password and Escape do nothing
  on the boot screen. Three wrong passwords skip it.
- **The question gives up after 30 seconds** (Kyle, Dec 6: "Yes but make
  it 30 seconds"): crypttab `timeout=30s`, so an unattended start goes on
  by itself.
- **The drive is unlocked before the rebuild** (found in the VM once the
  timeout was in).
  - The problem: the switch starts the new password step at once. With
    nobody to answer it, the step failed after 30 s, the switch reported
    failure (status 4), and gimbald put `drives.json` back although the
    system had already switched.
  - Now: gimbald unlocks the drive under its own name before the rebuild,
    so that step finds it unlocked and succeeds. The drive is locked again
    if the add is set back.
- **A switch that left services not started now keeps the change**
  (Kyle: "Can we fix this now").
  - The case: going back (H1) to a system whose crypttab lists a drive
    that's locked now meets the 30 s question, and NixOS's switch ends with
    status 4 and "the following units failed: …". The same happens
    whenever any service fails to start during a switch. gimbald used to
    count that as a failed change: it put the files back, and a go-back set
    the profile back, while the system had in fact switched.
  - Now (`gm_core::switch`): a rebuild or a go-back whose output has that
    line counts as done. The files that describe the running system are
    kept and recorded (H1), and the message adds what didn't start, in
    plain words. A locked drive of Settings → Drives: "Vault is locked:
    its password wasn't given. Unlock it in Settings → Drives." Anything
    else: "Some services didn't start: …. Restarting the computer may fix
    this; the details are under Details."
  - A build that fails never prints that line, so it still changes
    nothing.
  - RemoveDrive now stops an encrypted drive's unlock step
    (`systemctl stop systemd-cryptsetup@…`, which also locks it), so a
    system that lists it again really runs it. Before, the step stayed
    "active" with the drive locked.
- **An encrypted drive's name** is the label of the filesystem inside
  ("Vault"), not "Drive-11794ad0". Found in the VM.
- **Drives the system's own configuration mounts** (`configuration.nix`,
  `custom.nix`) show "Mounted at … by the system's configuration" and have
  no switch, so a drive is never mounted twice. Found on Kyle's desktop
  with `gm-drives`: `/mnt/nvme-storage`.
- **A failed try keeps the user's choices** on the drive's page (it had
  switched "Mount at start" back off). Rows use plain text, not markup.
- **"Unlock now"** asks the password on the drive's page, then calls
  udisks' Unlock. udisks uses the crypttab name, so the folder mounts
  (checked in the VM).
- **The prompt reads** "Please enter passphrase for disk gimbal-11794ad0 on
  /mnt/Vault". It's systemd's own text, with the drive's crypttab name and
  its folder.
- **VM tooling.** `tools/run-vm.sh` takes `VMDATA=…qcow2` for a data disk
  on its own PCIe root port; QEMU's q35 root bus can't hot-plug. It's
  documented in the VM's README.

## Checks

- **[observed] `scripts/check.sh` passes** (`m3-logs/check.log`).
  - **gm-core: 151.** New: reading the failed-units line and its words, the file, options, the crypttab line, folders,
    system partitions and grouping, states, the top folder, words.
  - **gimbald: 43**, 7 new (2 for switches with services that didn't
    start: an install keeps its change and says so; going back to a system
    with a locked drive isn't undone), run against fake mount, umount, findmnt, blkid,
    cryptsetup and ntfs-3g.probe:
    - try, write, rebuild, remove;
    - Fast Startup, busy and unsupported drives refused with nothing
      written;
    - a drive that won't open at its folder is set back;
    - an encrypted drive's wrong and right password, with the password in
      no file;
    - `drives.json` in H1's record and put back by going back.
  - **gm-system: 33.**
  - **UI: 93**, 4 new:
    - the list without the system;
    - Mount at start, then off, and Open Disks;
    - a drive open in Files closed first, and a bad folder refused;
    - an encrypted drive's password (wrong, right, cleared), Locked and
      Unlock now;
    - mounted by the configuration, BitLocker, and Not connected with Stop
      mounting it.

    The AI-off walk passes with the page in it.
- **[observed] `gm-drives` on Kyle's desktop** (read-only): the system disk
  (`/`, `/home`, EFI, swap, zram) left out; five data partitions grouped
  by disk.
- **[observed] The build VM.**
  - **Setup:** an installed-style config built from this tree; an 8 GB
    virtual data disk with ext4 "Data", NTFS "Games", exFAT "Stick", LUKS2
    "Vault" and ext4 "Old" (a folder owned by uid 1500). The test
    passwords were VM-only values.
  - **VM-only parts, removed afterwards** (`deploy-normal.log`): a polkit
    rule for kyle and autologin.
  1. **Adding drives** (`vm-1-add-drives.log`).
     - Data, Games, Stick (in the home folder) and Old were tried, saved
       and mounted, and kyle could write to each.
     - Data's empty top folder became kyle's.
     - Old got the other-account warning, and no owners changed.
     - `/etc/fstab` was generated with the options.
  2. **A hibernated NTFS drive** (`vm-2-ntfs-hibernated.log`): with a
     hibernation header in `hiberfil.sys`, the add was refused: "Windows
     didn't shut down fully on this drive (it's hibernated)…". Nothing was
     written.
  3. **The encrypted drive** (`vm-3-encrypted.log`).
     - A wrong password changed nothing.
     - The right one gave the crypttab line and the mount as kyle's.
     - The password was in no file under `/etc/nixos` or `/var/lib/gimbal`.
  4. **At start** (`vm-4-boot-prompt.log`, `vm-4b-skip.log`).
     - The start waited at the question from 4 s until the password was
       typed on the boot screen at 60 s. SSH came up right after, and the
       drive was mounted.
     - Enter and Escape didn't skip it. Three wrong passwords did: the
       desktop came up with the other drives mounted.
     - "Unlock now" through udisks unlocked it under the crypttab name, and
       the folder mounted.
  5. **Unplugged** (`vm-5-unplugged.log`, `screens/m3-unplugged.png`): the
     start took 20 s, with the encrypted drive's 5 s device timeout and no
     failed units. Opening `/mnt/Data` said "No such device" after 5 s, and
     the page lists the drives under "Not connected".
  6. **Going back** (`vm-6-go-back.log`): `gimbal back` to before the Vault
     was added removed it from `drives.json`, the crypttab and the mounts.
  7. **The 30 s timeout** (`vm-7-password-timeout.log`).
     - The first try showed the switch problem above. After the fix, adding
       the Vault took 22 s with nothing waiting.
     - Then a cold start with nobody typing: the question gave up at 34 s,
       30 s after it was asked. Startup finished in 45 s with the desktop
       up and only the Vault's step failed.
  8. **Going back to a system with a locked drive**
     (`vm-8-go-back-locked.log`).
     - The Vault was added (generation 162), then removed, which stopped
       its step and locked it.
     - `gimbal back 162` took 33 s (the password question's 30 s) and was
       kept: the profile moved on to 164, `drives.json` lists the Vault
       again, and the message ends "Vault is locked: its password wasn't
       given. Unlock it in Settings → Drives."
     - The first try showed the step left "active" after the removal, so
       nothing was asked; RemoveDrive now stops it.

  **The page in the real session** (`screens/m3-drives.png`): the VirtIO
  disk's partitions with their states, and no system disk.
- **Not checked:**
  - Clicking in the VM session: no input injection. The UI tests cover
    the page's buttons, and the VM used the same gimbald calls.
  - The same password as an encrypted system disk (DR9's "typed once"):
    the VM's system disk isn't encrypted. It's a laptop check if the
    laptop's is.
  - A boot-screen screenshot: QEMU's screen capture doesn't work with this
    VM's GL display. The prompt's text is from systemd's question file.
  - QEMU's display crashed once during a guest reboot (the EGL crash seen
    before). Cold starts were used after that.

## Release

- **Released** as v0.13.0 (`c72b9b8`, Kyle: "Release 0.13.0").
- **gimbal-nix:** main = stable = `df196ac` (`drives.nix`, the 30 s
  password timeout and the input bump).
- **Build VM** (`m3-logs/deploy-df196ac.log`): runs gimbal-manager-0.13.0,
  with the `gimbal.drives` polkit action, gimbald's 26 methods (AddDrive
  and RemoveDrive among them), and `cryptsetup` and `ntfs-3g` on its path.
  With no drives listed, there's no crypttab.
- **Package cache:** refreshed (`publish-cache-df196ac.log`). The signed
  narinfo for `h9pn1fhq…-gimbal-manager-0.13.0` was checked.

## Real hardware (Kyle, on the laptop)

1. **A drive at start.** A USB drive or expansion card: Mount at start,
   restart, then open it in Files and from another app.
2. **Unplugged at start.** Restart with it unplugged: the laptop starts
   normally.
3. **An encrypted drive.** If you have one: add it with its password and
   restart. The boot screen asks for it. If the laptop's own disk uses
   the same password, see whether you're asked once or twice.
