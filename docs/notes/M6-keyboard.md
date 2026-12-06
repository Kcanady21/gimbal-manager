# M6: Settings → Keyboard

Built by Claude, Dec 6, 2026. Kyle: "Build Keyboard as written". The brief
is `../gimbal-manager-prompts/M6-keyboard.md`. Logs and screenshots are in
`../gimbal-nix-prompts/m6-logs/`.

Version: Gimbal Manager 0.16.0, released Dec 6 with M6b and M7 (tag `v0.16.0` at `80d6880`; gimbal-nix `0bbc7e6`). Kyle: "Release 0.16.0".

## What was built

### gm-core: `keyboard.rs`

- **The layout list** from xkeyboard-config's `evdev.lst` (Gimbal
  Installer's parser, moved here and credited), with search, names in
  words, and the check gimbald uses.
- **`KeyboardSettings`:** layouts in order, the switch key, repeat (on,
  delay, speed), Caps Lock, Compose, Num Lock.
  - **To `keyboard.conf`:** every line written, so it replaces the main
    config's values.
  - **From Mango's files:** the generated config first (what the system
    set), then `keyboard.conf`.
  - The switch key is a Mango shortcut, except Caps Lock, which is XKB's
    `grp:caps_toggle`. Caps Lock switching and a Caps Lock remap exclude
    each other (switching wins).
- **`keyboard.json`** (schema 1: layout, variant), and the name check
  gimbald runs first.

### gimbald

- **`SetKeyboard(s layout, s variant) -> u job`**, polkit action
  `io.github.kcanady21.gimbal.keyboard` (admin password, kept for a few
  minutes like the others).
  - It checks the names, then the list (`GIMBALD_EVDEV_LST`, set by the
    NixOS module to xkeyboard-config's own).
  - It writes `keyboard.json` atomically and rebuilds; a failed rebuild
    puts the old file back.
  - The record says "Keyboard layout: English (US). The disk password at
    start, the login screen and the desktop use it."
- **`keyboard.json` joins H1's FILES,** so going back restores it.

### gm-system

- `keyboard.rs`: `watch_layout` follows `mmsg watch keyboardlayout` (only
  while the page is shown); `write_conf` writes `keyboard.conf` through a
  temporary file and a rename.
- `Client::set_keyboard`.

### gm-ui: `keyboard_page.rs`

- **Settings → Keyboard**, after Bluetooth, and `--keyboard`.
- **Layouts:**
  - in order, with up, down and remove; "Add…" opens a search over every
    layout;
  - the first row says "Main layout"; the row in use says "In use now"
    (KB7).
- **Switch layouts with** (two or more layouts): Super+Alt+Space,
  Ctrl+Alt+Space, Super+Ctrl+Space, Caps Lock, or no shortcut.
- **Key repeat:** on/off, Delay (150–1000 ms), Speed (10–60 per second).
  The sliders write once they rest for 0.3 s, so Mango reloads once.
- **Special keys:** Caps Lock key, Compose key, Num Lock on at start.
- **Try it:** a field to type in.
- **The main layout (KB2):** reordering or removing so that a different
  layout comes first writes `keyboard.conf` at once, so the desktop
  switches straight away. Then it asks gimbald, with the Library's progress
  dialog and your password. If that fails, the page and `keyboard.conf` go
  back.

### gimbal-nix

- **`keyboard.nix`** reads `keyboardFile` (`keyboard.json` beside
  `configuration.nix`) and sets `gimbal.keyboard.*` from it with
  `mkOverride 90`. The installer's plain lines in `configuration.nix` stay
  and lose (KB3).
- **`flake.nix`** passes `keyboardFile` like `drivesFile`; the VM and ISO
  configurations pass `null`.
- **`desktop/mango.nix`** sources `~/.config/mango/keyboard.conf` last on
  installed systems. The live ISO keeps `live-keyboard.conf`.
- **gimbal-manager's package** sets `GIMBAL_EVDEV_LST` in its wrapper:
  an installed system has no layout list on its path (seen in the VM).

## Different from the brief, or found while building

- **The default switch key is Super+Alt+Space, not Super+Space.**
  - Super+Space (and Alt+Space) already open Noctalia's launcher.
  - XKB's Alt+Shift and Ctrl+Shift switches fire inside other shortcuts:
    gimbal-nix binds several Alt+Shift keys, and apps use Ctrl+Shift.
  - So the Space choices are Mango shortcuts to its own
    `switch_keyboard_layout`, on combinations that are free (checked
    against gimbal-nix's binds). Caps Lock stays XKB's own.
- **Mango's Num Lock option is `numlock_on`,** not `numlockon` (found with
  `mango -p` in the VM; the brief had the internal name).
- **Mango refuses an empty value** (`xkb_rules_variant=`). It strips quotes
  after that check, so empty values are written `""`. Otherwise a variant
  set by the main config couldn't be cleared.
- **The layout list isn't on an installed system's path,** so both gimbald
  (its module) and the app (its wrapper) point at xkeyboard-config's own.
- **Rows for the layout list show at most 200 results;** the search
  narrows them.

## Checks

- **[observed] `scripts/check.sh` passes** (`m6-logs/check.log`).
  - **gm-core: 170**, 6 new: the list and search; one layout to the file
    and back; several layouts, options, repeat off; Caps Lock exclusion;
    the main config then the page's file; `keyboard.json` and names.
  - **gimbald: 44**, 1 new: SetKeyboard checks names (not in the list, not
    a name, empty), writes the file and rebuilds; H1 records it; a failed
    rebuild puts it back; going back restores the earlier file.
  - **gm-system: 42**, 2 new: Mango's line, the file written whole.
  - **UI: 109**, 3 new:
    - add a layout by search; the switch key, Caps Lock, Compose, Num
      Lock, repeat written to `keyboard.conf`; Caps Lock giving way;
      remove;
    - a new main layout goes to gimbald and the page shows its words; a
      failure puts the page and the file back;
    - the layout in use follows Mango.

    The AI-off walk passes with the page in it.
- **[observed] The build VM** (installed-style, this tree, VM-only
  autologin; `configuration.nix` has the installer's `us`/`workman`
  lines).
  1. **Step 0** (`step0-vm.log`): no `evdev.lst` on the path; `mango -p`
     on the generated config plus a `keyboard.conf`: `numlockon` unknown
     (`numlock_on` right), empty values refused, `""` accepted.
  2. **The desktop's settings** (`vm-1-desktop.log`, `screens/`):
     - the page read the system's English (Workman) and the stock repeat
       (`m6-1.png`);
     - a `keyboard.conf` with the page's own lines for Workman + German:
       Mango parsed its whole config with no errors, reloaded, and
       `mmsg dispatch switch_keyboard_layout` (what the shortcut runs)
       went to German and back;
     - the page marked German "In use now", then English (Workman)
       after a switch made while it was open (`m6-3.png`, `m6-4.png`).
  3. **The main layout through gimbald** (`vm-2-main-layout.log`):
     - SetKeyboard `us ""`: `keyboard.json` won over `configuration.nix`;
       the console keymap, the new initrd's keymap (the disk password)
       and Mango's generated config all changed;
     - H1 recorded it with a copy of `keyboard.json`;
     - back to `us workman`: all back;
     - a variant not in the list: refused, nothing changed.
  4. **A failing rebuild** (a broken line in `configuration.nix`,
     VM-only, removed after): "Couldn't change the keyboard layout to
     German. Nothing was changed."; `keyboard.json` and the generation as
     before.
  - Afterwards the VM is back on gimbal-nix `d07cda2`, with the test files
    removed (`deploy-normal.log`).
- **Not checked:**
  - **Typing in the VM** (no input there): pressing Super+Alt+Space, key
    repeat and Compose as felt, the Try field. Mango's parse and the
    `switch_keyboard_layout` action were checked instead.
  - **The page's own clicks in the VM:** covered by the UI tests, which
    write the same file the VM check used.
  - **Noctalia's layout popup:** none appeared at a switch. It may be off
    in Noctalia's settings, which Gimbal Manager doesn't touch.
  - **The login screen's layout** after a change: the greeter takes it
    from the same settings that changed, but it wasn't seen.
  - **The keyring prompt** from the VM-only autologin was closed, not
    answered.

## Real hardware (Kyle, on the laptop)

1. **Add a second layout;** switch with Super+Alt+Space; the page marks
   the one in use.
2. **Key repeat, Caps Lock and Compose:** change them and type in Try it.
3. **The main layout:** make another layout first, give the password,
   restart: the disk password prompt and the login screen use it. Then put
   Workman back first.
