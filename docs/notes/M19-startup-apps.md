# M19: Settings → Startup apps

Built by Claude, Dec 7, 2026. Kyle: "Build as written" (SA3 as written:
Gimbal's own pieces hidden). The brief is
`../gimbal-manager-prompts/M19-startup-apps.md`. Logs and screenshots are in
`../gimbal-nix-prompts/m19-logs/`.

Version: Gimbal Manager 0.28.0, released Dec 7 (Kyle: "Release 0.28.0"): tag
`v0.28.0` at `2cd8e10`; gimbal-nix main=stable=`dc4c38c` (input bump only)
with `m19-logs/relock.log`, `deploy-release.log`, `publish-cache-dc4c38c.log`.
The VM's QEMU display aborted while the system powered off, after its sync.
`qemu-img check` found only leaked clusters (wasted space, no harm).

## What was built

- **gm-core `startup.rs`:**
  - autostart `.desktop` entries read (Name, Icon, Exec, Hidden,
    `X-GNOME-Autostart-enabled`, OnlyShowIn/NotShowIn), with the person's
    files over the system's by file name;
  - Gimbal's own left out (gnome-keyring's secrets, pkcs11 and ssh,
    `xdg-user-dirs`, geoclue's demo agent, at-spi);
  - entries that wouldn't start on Mango left out;
  - the override that turns a system entry off, and `Hidden` set or cleared
    in the person's own file;
  - the unit name for a file (`app-print\x2dapplet@autostart.service`);
  - the delay drop-in both ways;
  - every line of words.
- **gm-system `startup.rs`:**
  - the folders (`~/.config/autostart`, every `$XDG_CONFIG_DIRS/autostart`);
  - files and drop-ins written whole;
  - `systemctl --user daemon-reload` and `is-active`;
  - GIO's apps, with their files, for Add.
- **Settings → Startup apps** (`startup_page.rs`), after Default apps, and
  `--startup`:
  - **Your startup apps:** one row per app, with its icon, a switch, its
    delay ("Starts 10 seconds after login") and "Running".
  - **Each row's menu:** Start (Right away, 10 seconds later, 30 seconds
    later, 1 minute later), and **Remove** for one the person added.
  - **Add an app…:** a searchable list of installed apps. The chosen app's
    `.desktop` file is copied to `~/.config/autostart`.
  - **How changes are made:**
    - off is `Hidden=true` (an override for a system entry, the key in the
      person's own);
    - on takes it away;
    - Start later is a `gimbal-delay.conf` drop-in;
    - each change ends with `daemon-reload`.
  - All of it is the person's own: no password.

## Different from the brief, or found while building

- **GNOME Disks' notice isn't listed.** Its file says `OnlyShowIn=GNOME;`,
  and on Mango systemd's condition skips it (`ConditionResult=no`,
  `Result=exec-condition`, `step0b-vm.log`). It never starts, so it isn't one
  of "your startup apps" (SA4's rule). On the laptop the page lists the print
  applet only.
- **Gimbal has no Background portal.** No portal backend here offers it
  (gtk, wlr, gnome-keyring and gimbal don't; `step0b-vm.log`). So a Flatpak
  app can't add itself at login through the portal: asking fails. The Add
  button is the way for now. A Background backend in Gimbal's own portal
  would be a feature of its own.
- **OnlyShowIn/NotShowIn:** systemd's generator still makes the unit and
  checks it with `ExecCondition` at login. The page leaves out the same
  entries that check would skip.
- **Logging out and in again doesn't run autostart again in the VM.** The
  user manager stays (linger) and greetd's autologin runs once per boot. So
  the login checks used a reboot. Rebooting from inside the VM crashed
  QEMU's headless display (EGL), so each check was a poweroff and a fresh
  start.
- **A crash fix:** Add closed its dialog while still holding the page's
  `adding` borrow, and the dialog's closed handler aborted. Found by the UI
  test.

## Checks

- **[observed] `scripts/check.sh` passes** (`check.log`).
  - **gm-core: 270 (5 new):**
    - entries from real files (the print applet's, xdg-user-dirs');
    - the person's over the system's;
    - Hidden and enabled=false;
    - Gimbal's own left out;
    - OnlyShowIn/NotShowIn for Mango;
    - unit names with `-` and `.`;
    - drop-ins both ways;
    - words.
  - **UI: 155 (1 new):**
    - the list (Gimbal's own and a KDE-only entry absent, Running shown,
      enabled=false's note);
    - a system entry off and on (the override appears and goes);
    - Disks' enabled=false entry off and on;
    - Start later 30 s and back (the drop-in and its folder go);
    - Add an app with search;
    - the person's own off, on, 10 s, and Remove (its file and drop-in go);
    - a failed change saying so;
    - the AI-off walk.
- **[observed] Step 0** (`step0-laptop.log`, `step0-vm.log`,
  `step0b-vm.log`):
  - `OnlyShowIn=KDE`, `NotShowIn=mango` and `OnlyShowIn=mango` each became
    a unit, each with its `ExecCondition`;
  - removing the delay drop-in and `daemon-reload` left the unit with no
    `ExecStartPre`, as before;
  - the Background portal isn't there.
- **[observed] The build VM** (gimbal-manager 0.28.0 from this tree, an
  installed-style system with autologin; screenshots in `screens/`):
  1. **The page** (`m19-1-page`): Print Queue Applet, "Starts at login ·
     Running".
  2. **Off** (`m19-2-off`, `vm-1-off.log`):
     - the override `print-applet.desktop` with `Hidden=true` was written;
     - the unit left `xdg-desktop-autostart.target`'s wants;
     - after a reboot the applet wasn't running.
  3. **Back on, and Gimbal Text added with 10 seconds later**
     (`m19-3-add-search`, `m19-4-menu`, `m19-5-delay`, `vm-2-add.log`):
     - the override was removed;
     - Gimbal Text's file was in `~/.config/autostart` and the drop-in in
       `~/.config/systemd/user/app-io.github.kcanady21.GimbalText@autostart.service.d/`;
     - after a reboot both were running;
     - Gimbal Text's unit started at 12.40 s and its program at 22.42 s:
       10.0 s later. The page said "Starts 10 seconds after login ·
       Running" (`m19-6-after-login`).
  4. **Remove** (`m19-7-removed`, `vm-3-remove.log`):
     - the file and the drop-in were gone;
     - after a reboot Gimbal Text didn't start;
     - the print applet still did.
  - **Afterwards** (`restore.log`):
    - `~/.config/autostart` removed (empty);
    - the VM back on gimbal-nix `0b24c15` (its 0.27.0 system, no failed
      units);
    - synced and powered off; SSH stopped answering.
- **Not checked:**
  - **An app adding itself** through its own "start at login" (a host app
    writing `~/.config/autostart`). The page reads that folder, so it
    would show. Flatpak apps can't add themselves (no Background portal).
  - **"1 minute later" and "30 seconds later" at a real login.** 10 s was
    checked; the others use the same drop-in.

## Real hardware (Kyle, on the laptop)

1. Startup apps lists Print Queue Applet, "Starts at login · Running".
2. Add an app (say Gimbal Text), log out and in (or restart); it opens.
   Then Remove it.
