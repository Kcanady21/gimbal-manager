# M17: Settings → Accessibility

Built by Claude, Dec 7, 2026. Kyle: "Build as written" (AC4 and AC5 as
written). The brief is `../gimbal-manager-prompts/M17-accessibility.md`.
Shake to find is Mango's: `../mango-prompts/A1-shake-to-find.md` and its
notes. Logs and screenshots are in `../gimbal-nix-prompts/m17-logs/`.

Version: Gimbal Manager 0.26.0, released Dec 7 (Kyle: "Release 0.26.0"): tag
`v0.26.0` at `de0c09a`. It comes with:
- **Kyle's Mango fork:** `local/shake-to-find` = `fa10ad13`, pushed;
- **gimbal-nix:** main=stable=`3d216e9`. That is the input bump and relock
  of Gimbal Manager and Mango, on top of `53bd2a2` (the `source_optional`
  line, `cursor_shake=1`, the Mango input on `local/shake-to-find`).

The logs are `m17-logs/relock.log`, `deploy-release.log` and
`publish-cache-3d216e9.log`. The release built the same store paths the VM
checks ran on: Gimbal Manager `7fykfrkc…`, Mango `71mgkxm…`.

## What was built

- **gm-core `accessibility.rs`:**
  - the text sizes (100/125/150%) and pointer sizes (24/32/48/64);
  - `accessibility.conf` both ways;
  - `Settings::read` (GTK's values and the file into what the page shows:
    the nearest choices, Mango's pointer size first, shake on unless the
    file turns it off, animation reduced when either side has it off);
  - what each side gets;
  - the words.
- **gm-system `accessibility.rs`:**
  - GTK's four keys through GSettings. The schemas are looked up first,
    since GIO aborts on a missing one; only keys that differ are written.
  - The file beside Mango's config, written whole. Mango notices the change
    and reloads by itself (its config watcher), as with `pointer.conf`.
- **Settings → Accessibility** (`accessibility_page.rs`), after Mouse &
  touchpad, and `--accessibility`:
  - **Seeing:**
    - **Text size:** "In apps. Some use it when they next start."
    - **High contrast.**
    - **Pointer size.**
    - **Shake to find the pointer:** "Shake the mouse quickly and the
      pointer grows for a moment".
    - **Reduce animation:** "Windows and apps change without moving or
      fading".
  - **The bar and panels:** Noctalia's own size and animations, with a
    button to **Noctalia's settings** (`noctalia msg settings-open`).
  - **Saving:** each change saves both sides at once. A failed save says so
    and shows what's in effect again. The page reads everything again each
    time it's shown.
- **gimbal-nix** (local):
  - `desktop/mango.nix` sources `~/.config/mango/accessibility.conf` after
    `pointer.conf`;
  - `desktop/mango/config.conf` has `cursor_shake=1` (AC5);
  - `flake.nix`'s Mango input is `local/shake-to-find`. `flake.lock` isn't
    relocked yet: the branch isn't on GitHub.

## Different from the brief, or found while building

- **Shake's travel threshold is 600 px**, not 1200 (A1's notes): 1200 needed
  a violent shake.
- **At pointer size 48 or 64, a shake grows it only to 96:** Bibata Modern
  Ice's largest cursor. At 24 the growth is the full 3× (72).
- **Reduce animation off leaves Mango's animation to Gimbal's config.** The
  file then has no `animations` line, rather than `animations=1`.
- **The pointer size is always in the file**, even at Normal, so Mango's
  and GTK's sizes agree.
- **Noctalia's settings open on its Appearance page**, which has its own
  Accessibility and Motion tabs. The button opens the settings without
  choosing a page.

## Which apps follow (the build VM)

- **GTK 4 / libadwaita apps** (Gimbal Manager, Files, Text): text size and
  high contrast at once, through the settings portal.
  - GTK reads `text-scaling-factor`.
  - The portal reported `org.freedesktop.appearance contrast` = 1 when high
    contrast was on.
- **Noctalia** (Qt): neither text size nor contrast (D17). Its own settings
  have them.
- **The pointer:** Mango draws most apps' cursors (the cursor-shape
  protocol), so `cursor_size` reaches them. GTK's `cursor-size` covers apps
  that draw their own.
- **Not checked:** Qt apps other than Noctalia, Electron apps and X11 apps
  (brief step 0). The VM had none set up to look at.

## Checks

- **[observed] `scripts/check.sh` passes** (`check.log`).
  - gm-core: 261 (3 new: the file both ways, the page from both sides,
    what each side gets).
  - UI: 152 (1 new). It covers:
    - each control writing its GTK key or the file, or both;
    - shake off and back on, and reduce animation off again;
    - a value changed elsewhere read back;
    - a failed save going back to what's in effect;
    - Noctalia's button;
    - the AI-off walk.
  - gimbald: 50.
- **[observed] Mango's detector test** and the VM shake checks: A1's notes.
- **[observed] The build VM** (a stage with this tree, the gimbal-nix
  changes and Mango from `local/shake-to-find`; screenshots in `screens/`,
  values in `vm-1-settings.log`):
  1. **The page** (`m17-1`): Gimbal's defaults (Normal, Normal (24), shake
     on).
  2. **High contrast and Larger text** (`m17-2s`, `m17-3s`):
     - Gimbal Manager's borders strengthened and its text grew at once;
     - `text-scaling-factor` 1.5, `high-contrast` true, the portal's
       `contrast` 1;
     - the file had `cursor_size=24` and `cursor_shake=1`.
  3. **Pointer size Larger (48)** (`m17-4c`, `m17-5c`): `cursor-size` 48,
     `cursor_size=48` in the file, and Mango's pointer at the new size at
     once.
  4. **Shake off** (`m17-offs`): `cursor_shake=0`, and a shake did nothing.
     **Back on with reduce animation** (`m17-on48s`): `animations=0`,
     `layer_animations=0`, `enable-animations` false, and the shake grew the
     pointer to 96.
  5. **Noctalia's settings** (`m17-6s`) opened beside the page.
  6. **Shake to find before, during and after**, over an app's I-beam
     (`m17-shake-all`).
  - **Afterwards** (`restore.log`):
    - GTK's keys reset, the file removed, the test mouse unplugged;
    - the VM back on gimbal-nix `485f81b` (its 0.25.0 system `n6dfxmr…`,
      Mango `9lxwlf…` as before);
    - synced and powered off; SSH stopped answering.
- **Not checked:**
  - **Reduce animation's effect on Mango's windows on screen.** The values
    were written and Mango reloads them, but a window opening wasn't
    filmed.
  - **A pointer-locking app** while shaking, a touchpad, two monitors and
    the laptop's 1.5 scale.

## Real hardware (Kyle, on the laptop)

1. Shake the touchpad's pointer, then a mouse's. Say if it fires while
   you're aiming or working (the 600 px travel threshold).
2. Larger text and pointer, high contrast and reduce animation, then back.
3. In a game or a remote desktop that locks the pointer, a shake does
   nothing.
