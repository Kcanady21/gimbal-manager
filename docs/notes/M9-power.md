# M9: Settings → Power

Built by Claude, Dec 6, 2026. Kyle: "Build as written". The brief is
`../gimbal-manager-prompts/M9-power.md`. Logs and screenshots are in
`../gimbal-nix-prompts/m9-logs/`.

Version: Gimbal Manager 0.18.0, released Dec 6 (Kyle: "Release 0.18.0"):
tag `v0.18.0` at `6d066c9`; gimbal-nix main=stable=`3fa7f4f` with
`power.nix` (`m9-logs/deploy-release.log`, `publish-cache-3fa7f4f.log`).

## What was built

### gm-core: `power.rs`

- **`power.json`** (schema 1), checked before gimbald writes it:
  - the lid on battery, and plugged in: sleep then hibernate, sleep,
    hibernate, lock, do nothing;
  - the power button: power off, sleep, hibernate, show the power menu, do
    nothing;
  - the hibernate delay: 30 min, 1 h, 90 min, 3 h or 6 h.
- **What's in effect** comes from logind's values (PW6). `power.json` only
  answers two things logind can't:
  - whether "ignore" on the power button means the menu or nothing;
  - the delay.
- **In words:**
  - the battery: "On battery, 4 hours 50 minutes left"; health: "Worn:
    holds 85 % of the charge it held when new, after 148 charge cycles";
    the charge limit: "Stop charging at 80 %, start again below 75 %";
  - the power modes, and why performance is held back;
  - Noctalia's idle timers ("After 4 minutes 30 seconds", "Off");
  - the whole setting, for History.

### gimbald

- **`SetPower(s json) -> u job`**, polkit `io.github.kcanady21.gimbal.power`
  (admin password, kept a few minutes).
  - It checks the JSON and writes it again from what it read, then
    rebuilds. A failed rebuild puts the old file back.
  - History records it: "Power: Closing the lid: Hibernate on battery, Lock
    the screen when plugged in; the power button: Show the power menu;
    hibernate after 3 hours of sleep."
- `power.json` joins H1's files, so going back restores it.

### gm-system: `power.rs`

- **power-profiles-daemon** (its new name, then `net.hadess`): the modes,
  the one in use, and changing it.
- **UPower:** the battery, the lid, being on battery, and
  `EnableChargeThreshold`.
- **logind:** the lid and power-button values, and `CanHibernate`.
- **A watch:** `PropertiesChanged` from all three while the page is shown.
- **Noctalia:** its idle values (`noctalia msg config-get`), and opening its
  settings at Power.
- Errors are in plain words. A refusal says only the person at the screen
  can change it.

### Gimbal Manager: `power_page.rs`

- **Settings → Power**, after Mouse & touchpad, and `--power`.
- **Battery** (only with a battery): the level with a bar, its state,
  health, and **Preserve battery health** (only where UPower supports it).
- **Power mode:** one row each for the modes power-profiles-daemon offers,
  in the order saver, balanced, performance. A held-back reason shows under
  the heading.
- **When the lid is closed** (only with a lid): on battery, when plugged in,
  and "Hibernate after sleeping for" (only while a choice hibernates).
- **Power button.** Hibernate choices appear only where hibernation works.
- **When idle:** Noctalia's three timers, read-only, with "Change these in
  Noctalia's settings". Without Noctalia, the section says the desktop shell
  decides.
- **Changes:**
  - the mode and the charge limit change at once, with no password;
  - the lid, the power button and the delay go through gimbald, with the
    Library's progress dialog. On a failure, the page shows what's in
    effect again;
  - changes made elsewhere show at once.

### gimbal-nix

- **`power.nix`** (new, in desktopModules):
  - options `gimbal.power.{lid, lidPluggedIn, powerKey,
    hibernateDelayMinutes}`, set from `power.json` with `mkOverride 90`;
  - `HandlePowerKey` (`menu` becomes `ignore`);
  - **a reload trigger for logind** (see below).
- **`laptop.nix`:** the lid on battery and plugged in, and the delay, come
  from those options. The defaults are unchanged.
- **`desktop/mango.nix`:** `bind=NONE,XF86PowerOff,spawn,noctalia msg
  panel-toggle session`, added only when the power button is set to the
  menu.
- **`flake.nix`:** `powerFile` like `keyboardFile`; `null` for the VM and the
  ISO.

## Different from the brief, or found while building

- **The power menu's binding is generated, not a default shortcut.**
  - Step 0 found that logind doesn't grab the power key: Mango sees it too.
    A binding that was always there would open the menu while the computer
    goes to sleep or powers off.
  - So `mango.nix` adds the binding only when the menu is chosen, at the
    same rebuild that tells logind to ignore the key. It isn't listed on the
    Keyboard shortcuts page.
- **logind didn't take the change until a restart.**
  - A NixOS switch reloads logind only when its unit changes, and
    `logind.conf` isn't part of the unit. The first VM try switched (new
    generation, Mango's binding, `sleep.conf` 3 h), but logind kept its old
    lid and power-button values.
  - `power.nix` now gives `systemd-logind` a reload trigger on
    `logind.conf`. Its unit is `Type=notify-reload`, and sessions stay.
    With it, each change applied at once in the VM.
- **Noctalia's settings open at its Power section, not the Idle tab.**
  - `settings-open` takes the section only (`power`; `idle`, `power/idle`
    and the like fall back to Appearance).
  - It only goes to a section when it opens, so an open settings window is
    closed first.
  - The page says the timers are on the Idle tab.
- **The power mode needs the desktop's own session.** Started over SSH, the
  page (and `powerprofilesctl`) were refused by polkit, which allows the
  active local session only. Started from the desktop (Super+/), it
  switched with no password.

## Checks

- **[observed] `scripts/check.sh` passes** (`m9-logs/check.log`).
  - **gm-core: 191**, 4 new: the file both ways and its checks; what's in
    effect; the battery in words; the modes and idle in words.
  - **gimbald: 45**, 1 new: SetPower writes, rebuilds and records; bad
    JSON, an unknown delay or action, or another version is refused before
    anything; a failed rebuild puts the file back; going back restores the
    earlier file.
  - **UI: 122**, 3 new:
    - a laptop: battery, health, charge limit, modes, a change from
      elsewhere followed, lid, power button, idle and its button, nothing
      sent to gimbald;
    - lid, delay, plugged-in and power button through gimbald, and a
      failure;
    - a desktop: no battery or lid, no hibernate choices, idle left to
      another shell.

    The AI-off walk passes with the page in it.
- **[observed] Step 0** (`step0-vm.log`, `step0-laptop.log`): the laptop's
  battery, UPower's charge limit and polkit, power-profiles-daemon, logind;
  Noctalia's `session` panel and `power` section, idle values read; with
  logind ignoring the key, QEMU's power button reached Mango's binding and
  opened Noctalia's menu (`screens/step0-power-key-menu.png`).
- **[observed] The build VM**, installed-style (VM-only autologin):
  1. **SetPower through gimbald** (as root over D-Bus, as in M6's check;
     `vm-1-setpower.log`). `power.json` was written and rebuilt; `sleep.conf`
     went to 180 min; Mango's config got the binding; History recorded it.
     Then logind (after the reload-trigger fix): lid `hibernate`, plugged-in
     `lock`, power key `ignore`, at once, with the session kept.
  2. **The power button with the menu chosen:** Noctalia's power menu
     opened and the VM stayed up (`screens/m9-1-power-key-menu.png`). That
     was after a cold restart, so logind keeps it across a boot.
  3. **The page** (`vm-2-page.log`, `screens/m9-2-page.png`):
     - no Battery or lid sections (the VM has neither);
     - Power saver and Balanced;
     - the power button reads "Show the power menu";
     - Noctalia's idle values.
  4. **The mode:** clicking Power saver switched power-profiles-daemon; a
     change made elsewhere (`powerprofilesctl set balanced`) showed on the
     open page by itself (`screens/m9-3-mode-followed.png`).
  5. **"Change these in Noctalia's settings"** opened Noctalia's settings
     at Power (`screens/m9-4-noctalia-power.png`).
  6. **A failing rebuild** (a VM-only broken line in `configuration.nix`,
     removed after; `vm-3-failed-rebuild.log`): "Couldn't change the power
     settings. Nothing was changed."; `power.json`, logind and the
     generation as before.
  - Afterwards the VM is back on gimbal-nix `5448fb0` (0.17.0) with the test
    files and USB devices removed, and powered off (`deploy-normal.log`).
    Its logind kept the last test values until that power-off: the released
    config has no reload trigger yet.
- **Not checked:**
  - **The battery, the charge limit and the lid** (no battery or lid in the
    VM): covered by the UI tests with a stand-in, and for the laptop.
  - **The page's lid, power-button and delay rows sending through gimbald
    with the password prompt:** the VM call was made as root. The UI test
    covers the page's side, and M6's prompt is the same code.
  - **Performance and a held-back reason** (the VM's power-profiles-daemon
    offers only two modes).
  - **The keyring prompt** from the VM-only autologin was cancelled, and
    Noctalia's lock screen (the VM had idled) was left by a cold restart,
    not unlocked.

## Real hardware (Kyle, on the laptop)

1. **Battery:** level, time left, health; plug in and out and watch it
   follow.
2. **Preserve battery health on:** charging stops at 80 % (UPower's 75/80).
3. **Power mode** here and in Noctalia's bar: each follows the other.
4. **Lid on battery "Sleep"** (no hibernate later), then plugged in "Do
   nothing" with the lid closed; then back to the defaults.
5. **Power button "Show the power menu":** press it once (the first update
   to 0.18.0 brings the reload trigger, so no restart is needed).
