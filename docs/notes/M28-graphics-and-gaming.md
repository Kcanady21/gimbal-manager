# M28: Graphics & gaming

Built by Claude, Dec 8, 2026. Kyle: "Build as written, but rework the
language a bit so it's not confusing; right now it kind of sounds like the
computer is going to restart which it isn't." The brief is
`../gimbal-manager-prompts/M28-graphics-and-gaming.md`. Part M28b is in
gimbal-session (`../gimbal-session-prompts/S6-switch-card.md`). Logs and
screenshots are in `../gimbal-nix-prompts/m28-logs/`.

Version: Gimbal Manager 0.37.0, local and not released. Local commits:
- gimbal-session `4d7e566` on `nixos` (what Gimbal OS builds) and the same
  change as `8add686` on `master` (this desktop's branch);
- gimbal-nix (`gaming.nix`, `gamingFile`).

At release, relock both the gimbal-manager and gimbal-session inputs.

## What was built

- **Settings → Graphics & gaming** (after Displays; `--graphics`):
  - **Desktop** (shown with two or more cards):
    - **"Draw the desktop with"**: the card your screens are on, or a card;
    - **"Drawing with now"**: from Mango's `fdinfo`, or "Can't tell";
    - when the screens are on another card: "Your screens are on the card
      in slot 03:00.0. Switch cards to draw there." and **Switch cards…**.
  - **The popup**, before anything happens:
    - heading: **"Switch the desktop to the card in slot 03:00.0?"**;
    - body: "Your apps and windows will close while the desktop moves to the
      other card. Save your work first. The computer keeps running, you stay
      logged in, and things running in the background carry on. The screens
      go dark for a few seconds.";
    - buttons: **Close apps and switch** (red), **Next time I log in**,
      **Cancel** (the default).
    - The words never say "restart" or "reboot", and a gm-core test checks
      that.
  - **Graphics cards**, one per card:
    - its name (two of the same model show **"Slot 03:00.0: …"**, slot
      first) and screens;
    - **Now**: busy %, memory (built-in graphics: "Reserved 2 GB (0.7 GB
      used) · shared up to 30 GB"), temperature (and the hottest), power of
      its limit, fan, every 2 s while shown; values a card doesn't report
      are left out;
    - **Drivers**: "Mesa 26.3.1 · RADV (Vulkan), radeonsi (OpenGL)";
    - **Hardware video**: "Plays H.264, H.265, VP9, AV1 · records …" from
      `vainfo`.
  - **Gaming**:
    - GameMode, with the Steam launch text and a Copy button;
    - frame rate overlay in Steam games;
    - GE-Proton in Steam;
    - Gamescope, with its launch text;
    - Steam at the login screen.

    The three Steam switches say "Set up Steam first, from the Store." and
    stay off until the Steam recipe is there.
- **gm-core:**
  - `graphics.rs`: the words, the `vainfo` and `fdinfo` parsing, the card
    choice (the same rule as gimbal-session), `GraphicsFile`, `GamingFile`;
  - `about.rs`: `graphics_by_slot`;
  - `gaming.json` added to History's files and Export & restore's choice
    files.
- **gm-system `graphics.rs`:** sysfs, `hwmon`, `lspci -mm -D`, `vainfo`,
  Mesa through `/run/opengl-driver`, Mango's `fdinfo`, `graphics.json`,
  `gimbal-session switch-card`, and Steam from `apps.json`.
- **gimbald:** `SetGaming` (polkit `io.github.kcanady21.gimbal.gaming`),
  with one rebuild and an undo on failure; RestoreChoices takes
  `gaming.json`.
- **gimbal-session (S6):**
  - `src/gpu.rs`: cards, `graphics.json` read without a JSON library, the
    pick, and `WLR_DRM_DEVICES` with the chosen `/dev/dri/cardN` first;
  - every start logs "drawing card: …";
  - **`gimbal-session switch-card`** talks to a private control socket
    (same uid, exactly `switch-card\n`). The running start then tears down
    as at logout but **keeps the login, the start process and its watcher**,
    and starts Mango again on the new card. If the chosen card doesn't come
    up, wlroots' own choice is tried once. **A crash still ends the
    session.** `status` shows the next start's card.
- **gimbal-nix `gaming.nix`:**
  - `libva-utils` for everyone;
  - from `gaming.json`: GameMode with renice plus the `gamemode` group for
    every person; MangoHud; Steam's package with `extraEnv.MANGOHUD = "1"`;
    `proton-ge-bin`; Gamescope with `capSysNice`; Steam's
    `gamescopeSession`. Steam's settings apply only when the Steam recipe
    is there.

## Different from the brief

- **The wording (Kyle):** "Switch the desktop to …", "Switch cards…",
  "Close apps and switch". The command is `gimbal-session switch-card`, not
  `restart`.
- **Same-model cards** are named slot first ("Slot 03:00.0: Red Hat Virtio
  1.0 GPU"), and the drop-down list shows whole names. In the VM, the
  default list cut both names to "Red Hat Virtio 1.0 GPU (…", and they
  looked identical. Your two 7900s would have done the same.
- **The VM's second card** is a plain virtio GPU, because QEMU allows only
  one 3D virtio card. Mango drew on it in software. It couldn't pass frames
  to the 3D card's screen, so the VNC screen stayed on its last frame
  while the desktop drew on the second card. Two real GPUs do this
  multi-GPU copy (this desktop did it before the reboots).
- **`gimbal-accents` restarts with the desktop.** It belongs to the
  graphical session, so it stops and starts with it. Services that aren't
  tied to the desktop keep running, as the popup says.
- **gimbal-session `master` is behind `nixos`** by R1, R3 and R5, so S6 was
  picked onto it with two small conflicts. Master kept its own lines (no R1
  tests, its own usage line) and gained only S6's. It builds, clippy is
  clean, and its 135 tests pass.

## Checks

- **check.sh** passes (`m28-logs/check.log`): gimbald 55, gm-core 330, gm-system
  50, UI 163, cargo deny. One run (`check-run2-flatpak-flake.log`) failed
  `flatpak::tests::list_remove_and_update_through_the_stand_in` with "Text
  file busy". That's an existing race (a stand-in script run while another
  test's fork has it open). It passed 3 times on its own, and the next full
  run was clean.
- **gimbal-session:** 76 tests on `nixos` (6 new in `gpu.rs`), 135 on
  `master`, clippy clean.

**Build VM** (two cards via `VMGPU2=1`; gimbal-manager `54slni5w…-0.37.0`,
gimbal-session from the working tree):
1. **At login** (`vm-1-switch.log`): `WLR_DRM_DEVICES=/dev/dri/card1:/dev/dri/card0`.
   That's automatic: both cards report a screen, so the boot card wins. The
   control socket is there.
2. **The page** (`screens/m28-page.png`, `m28-combo.png`, `m28-popup.png`):
   - both cards with drivers and Mesa 26.3.1;
   - "No readings" (virtio has none), "Can't tell" (no GPU time);
   - the list with whole names, and the popup's words as above.
3. **Close apps and switch** to the second card:
   - a new Mango with `card0:card1`;
   - **the same start process (1324) and logind session 4**, and no login
     screen;
   - Gimbal Manager closed, as the popup said;
   - the desktop drew on the second card's screen (`m28-virtual2.png`:
     the bar and dock, no windows);
   - gimbal-session's log reads "switch-card: closing the desktop and
     starting it again on the chosen card; the login stays", then "drawing
     card: card0 (0000:00:03.0, chosen …)", then "ready".
4. **Back from the command line** (`graphics.json` set to `auto` +
   `gimbal-session switch-card`): "The desktop is moving to card1 …";
   `card1:card0` again, the same start process, and the main screen
   captures again.
5. **Refused:** a wrong request (`restart`) and a request from root both
   got `no`, and Mango kept running. The socket is `srwx------` kyle.
6. **A crash still ends the session:** after `kill -9` of Mango, no Mango,
   no start process, and the login screen.
7. **GG5:** the login screen has a session menu ("Gimbal ⌄",
   `m28-greeter.png`). Evaluated with Steam: the sessions are `["gimbal",
   "steam"]` and the greeter's default stays `gimbal`.
8. **Gaming** (`vm-2-gaming.log`):
   - **GameMode + Gamescope on** through gimbald: one rebuild, no failed
     units; kyle is in `gamemode`; `gamemoderun true` returns 0; the
     `/run/wrappers/bin/gamescope` wrapper is there;
   - **evaluated with the Steam recipe:** `MANGOHUD=1` is in Steam's own
     derivation, the compatibility tools are `proton-ge-bin-GE-Proton11-12`,
     and MangoHud is installed;
   - **all off again:** both removed.
   - The first off request, sent from a root SSH login, ended with
     switch-to-configuration status 4: root's own user manager was going
     away mid-switch, so its "user activation for root" failed. gimbald
     then put `gaming.json` back while the system had already switched,
     which is its existing rule for a failed switch. Sent again as kyle,
     it was clean, and the file and the system agreed. Worth knowing:
     status 4 after a successful switch leaves the file and the system out
     of step.
9. **Afterwards** (`vm-3-cleanup.log`):
   - test files removed;
   - the VM back on the release (`08a5bda`, system `qzwhazyl…`), powered
     off;
   - `tools/run-vm.sh` keeps `VMGPU2=1` as an option (noted in its
     README).

**Not seen:**
- real readings: busy, temperature, power, fan and hardware video (the
  VM's virtio card has none; that's for the laptop and this desktop);
- "Drawing with now" naming a card (virtio has no GPU time in `fdinfo`);
- the two-7900 switch on this desktop;
- Steam itself installed;
- the Steam session started from the login screen.

## Released

Dec 8 as v0.37.0 (Kyle: "Release 0.37.0"):
- gimbal-manager tag `v0.37.0` at `a696cad`;
- gimbal-session `nixos` (`4d7e566`) and `master` (`8add686`) pushed;
- gimbal-nix main=stable=`10091eb` (with `11ce39f`), both inputs relocked
  (`m28-logs/relock.log`; gimbal-session's source hash is the one the VM
  checks used);
- `deploy-release.log`: the release builds are the tested
  `54slni5w…-gimbal-manager-0.37.0` and `41z21vhf…-gimbal-session`; no
  failed units; `vainfo` and the `gimbal.gaming` action are there;
- `publish-cache-10091eb.log`: both signed (`gimbal-cache-1`);
- the VM powered off normally.

Not on the laptop or the ISO yet (UPDATE-QUEUE.md). On this desktop,
gimbal-session `master` needs reinstalling (Kyle, `install.sh`) before
`switch-card` works here.
