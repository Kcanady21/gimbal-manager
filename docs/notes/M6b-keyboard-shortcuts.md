# M6b: Settings → Keyboard → Keyboard shortcuts

Built by Claude, Dec 6, 2026. Kyle: "Build both as written" (this and M7).
The brief is `../gimbal-manager-prompts/M6b-keyboard-shortcuts.md`. Logs and
screenshots are in `../gimbal-nix-prompts/m7-logs/` (`vm-2-shortcuts.log`),
since it was checked together with M7.

Version: Gimbal Manager 0.16.0, released Dec 6 with M6 and M7 (tag `v0.16.0`
at `80d6880`; gimbal-nix `0bbc7e6`, `m7-logs/deploy-release.log`,
`publish-cache-0bbc7e6.log`).

## What was built

### gm-core: `shortcuts.rs`

- **Mango's binding lines** (`bind`, its flagged forms, `mousebind`,
  `axisbind`, `gesturebind`) read and written.
  - Keys compare as Mango does: letters without case, modifiers as a set.
  - A `spawn` command is kept whole, commas and all.
- **Keys in words and key caps:** `Super` `Shift` `↑`, "Print Screen",
  "Volume Up key", "Tap Super" (keyd's F13).
- **The catalog** (SK2): about 100 actions in plain words, by group:
  - every one of gimbal-nix's 104 defaults (a test fails if one has no
    words);
  - the useful ones with no key yet: Mango's (maximize, center, workspaces
    1–9 and moving windows there, the keyboard layout) and Noctalia's
    (Wi-Fi, Bluetooth, night light, Do Not Disturb, keep awake, dark or
    light, power mode, lock, sleep, media keys, more screenshots,
    wallpaper);
  - "important" ones (the launcher, close the window, log out) warn before
    they're taken.
- **`shortcuts.json`:** the user's changes only (from: the default binding;
  to: its keys now, or none).
  - **`shortcuts.conf`** = the defaults with the changes, the user's keys
    winning over any default that had them.
  - A default that changed upstream keeps the user's keys as their own.
  - Going back to where it started drops the change.
- **The page's rows:** what's in effect, defaults now without a key, and
  the catalog's unbound actions; search by words or keys.

### Gimbal Manager

- **`shortcuts_page.rs`:** Settings → Keyboard → "Keyboard shortcuts".
  - A search field; groups; key caps; "No shortcut" rows; "Changed.
    Gimbal's: Alt+Q" under changed ones.
  - An edit button on each keyboard row. Mouse, scroll and gestures are
    listed read-only (SK6).
  - "Inside Noctalia's panels": its panel keys, read-only, with "Change
    these in Noctalia's settings" (SK5).
  - "Reset all shortcuts", after a question.
- **The capture dialog** (SK3): "Press the new keys…".
  - While it's open, Mango's shortcuts are held back (the
    keyboard-shortcuts-inhibit protocol), so pressing Alt+Q records it
    instead of closing the window.
  - Keys already used: "Super+W already does “Close the window”. Use it for
    … instead? … is left with no shortcut.", plus a warning for important
    ones.
  - Remove shortcut, Back to default.
- **`--shortcuts`** opens the page; **`--apply-shortcuts`** writes
  `shortcuts.conf` with no window (for home-manager).

### gimbal-nix

- `desktop/mango/config.conf`: the bindings moved to
  `desktop/mango/default-shortcuts.conf`; `config.conf` sources
  `~/.config/mango/shortcuts.conf` in their place.
- `desktop/mango.nix`: links the defaults to
  `~/.config/mango/default-shortcuts.conf`. After each switch, home-manager
  runs `gimbal-manager --apply-shortcuts`; if that fails, it copies the
  defaults, so Mango is never left without shortcuts.
- **Super+/** opens the page (SK8).

## Different from the brief, or found while building

- **The page's rows name each binding by its keys** (`sc-edit-killclient@ALT,q`):
  "Close the window" has two defaults (Alt+Q and the extra mouse button), and
  an early test changed the wrong one.
- **Keys in the VM** came from QEMU's own keyboard (its monitor's
  `sendkey`), not `wtype`: in this session `wtype`'s keys reached nothing,
  even with Gimbal's input method stopped. The VM's layout is Workman, so the
  checks use keys that sit in the same place.

## Checks

- **[observed] `scripts/check.sh` passes** (`m7-logs/check.log`).
  - **gm-core: 5 new** for this: lines and keys; every gimbal-nix default
    has words; changes over defaults (change, back, remove, new, changed
    upstream, saved); a key given to another action; the rows and search.
  - **gm-system:** `apply_shortcuts` (written, and an error without
    defaults).
  - **UI: 3 new:** the list in words with search by keys and words and
    Super+/; changing by pressing keys with a conflict, back to default,
    reset all; removing, and the Keyboard page's row.
- **[observed] The build VM** (installed-style, VM-only autologin).
  1. Home-manager's step wrote `shortcuts.conf` (91 bindings); Mango parsed
     its whole config with no errors.
  2. The page in the real session (`screens/m7-2.png`): groups, words, key
     caps, "No shortcut".
  3. **Super+/ pressed** on the keyboard opened it (`screens/m7-15.png`).
  4. **Close the window changed** from Alt+Q to Super+X (`shortcuts.json`
     written as the page writes it, then `--apply-shortcuts`): Alt+Q left
     the window open, Super+X closed it.
  5. **An update that adds a default** (a VM-only Super+F12 in the defaults,
     then a rebuild): it arrived, the change stayed, Alt+Q stayed gone.
  - Afterwards the VM is back on gimbal-nix `d07cda2`, its test files
    removed (`deploy-normal.log`).
- **Not checked:** clicking through the capture dialog in the VM (the UI
  tests cover it, and the VM used the same files it writes); "Change these
  in Noctalia's settings" opening Noctalia.

## Real hardware (Kyle, on the laptop)

1. Super+/; search for something you've wondered about ("screenshot",
   "Alt+Shift").
2. Change one shortcut, use it, then Back to default.
3. Give a "No shortcut" action a key (Wi-Fi, night light) and use it.
