# M8: Settings → Mouse & touchpad

Built by Claude, Dec 6, 2026. Kyle: "Build as written". The brief is
`../gimbal-manager-prompts/M8-mouse-and-touchpad.md`. Logs and screenshots
are in `../gimbal-nix-prompts/m8-logs/`.

Version: Gimbal Manager 0.17.0, released Dec 6 (Kyle: "Release 0.17.0"):
tag `v0.17.0` at `3a65ba7`; gimbal-nix main=stable=`5448fb0` with the
`source_optional` line and corrected comments (`m8-logs/deploy-release.log`,
`publish-cache-5448fb0.log`).

## What was built

### gm-core

- **`pointer.rs`** (new):
  - **`PointerSettings`** (MT1, MT3):
    - the touchpad: on, off, or off while a mouse is plugged in; speed; tap;
      tap and drag; drag lock; natural scrolling; two fingers or the edge;
      scroll speed; the corner or two fingers for right-click; off while
      typing;
    - the mouse: speed; acceleration (adaptive or flat); natural scrolling;
      scroll speed; left-handed (for the touchpad's buttons too);
    - middle-click paste;
    - each mouse's own speed and acceleration.
  - **`pointer.conf` both ways.** Every line is written, so the file replaces
    the main config's values. The settings are read from the main config
    first (what gimbal-nix set), then from the page's file. Mango's numbers
    are given in words. Each mouse's rule is a
    `device_rule=name:…,accel_profile:…,accel_speed:…` line.
  - **Mango's device list** (`mmsg get all-devices`). A mouse is a pointer
    that isn't:
    - a touchpad, or a touchpad's twin (a touchpad also lists a "Mouse"
      device with the same vendor and product);
    - a keyboard's media keys ("Consumer Control", "System Control").

    Each name is listed once. keyd's pointer is named in words ("Mice that
    keyd handles").
- **`shortcuts.rs`** now handles mouse buttons, the scroll wheel and swipes
  as well as keys (MT4):
  - **Each change keeps its kind** (`bind`, `mousebind`, `axisbind`,
    `gesturebind`). A change file without kinds reads as keys, so 0.16.0's
    `shortcuts.json` still works. Alt + left button isn't Alt+L.
  - **The swipes** (`gestures`, `Changes::set_gesture`). Each swipe can do
    any of 16 moves (focus, workspaces, overview, the launcher, the Control
    Center, minimize, full screen), or nothing. Choosing its default action
    again drops the change.

### gm-system

- **`pointer.rs`:** Mango's device list, and `pointer.conf` written whole (a
  temporary file, then a rename).
- **`keyboard::mango_socket`:** `mmsg` finds Mango's socket in the runtime
  folder when `MANGO_INSTANCE_SIGNATURE` is missing (as M7's daemon does).
  The device list, the layout watch (M6) and the open apps (M7) use it.

### Gimbal Manager

- **Settings → Mouse & touchpad** (`pointer_page.rs`), after Keyboard in the
  sidebar, and `--mouse`.
  - **Touchpad**, **Touchpad swipes** (one choice per swipe), **Mouse**,
    **Each mouse** (a switch per mouse for its own speed and acceleration),
    **Middle click pastes**, **Try it**.
  - **Each section shows only when its kind of device is connected**
    (MT7). Mango's list is read again every two seconds while the page is
    shown. If the list can't be read, every section shows.
  - **Saving:** switches and lists save at once; sliders save once they
    stop for 0.3 s, so Mango reloads once.
  - **Swipes are saved like shortcuts:** in `shortcuts.json` and
    `shortcuts.conf`.
  - **Try it** says what it got: Left, Middle or Right click; Double click;
    "Scrolled down 3" (a touchpad's smooth scroll says "Scrolled down").
- **Keyboard shortcuts** (MT4):
  - the mouse-button and scroll rows have the edit button;
  - **the capture dialog takes a key plus a click, or a key plus a scroll.**
    A plain left or right click is refused ("Hold a key like Super or Alt
    while you click or scroll, so the click still works in apps"); a plain
    middle click is allowed;
  - **swipes** are shown in words ("Swipe four fingers up"), with "Change
    it in Mouse & touchpad" and no edit button.

### gimbal-nix

- `desktop/mango.nix`: `source_optional=~/.config/mango/pointer.conf` after
  `keyboard.conf` on installed systems.
- `desktop/mango/config.conf`: the "need relogin" comments are replaced. A
  reload re-applies the settings (Mango's `reapply_pointer`), and the page
  changes them.

## Different from the brief, or found while building

- **The wheel over a slider scrolls the page** unless the slider was
  clicked or tabbed to first.
  - In the VM, scrolling down the page moved the speed slider of the mouse
    under the pointer to "Slower" (`screens/m8-7-…`). GTK's sliders take
    the wheel, and this page has up to two per mouse.
  - Now only a focused slider takes the wheel. Elsewhere the wheel scrolls
    the page the way GTK's own scrolled window does.
- **Mango's socket found without the variable.** Started without
  `MANGO_INSTANCE_SIGNATURE`, `mmsg` failed, so the page showed everything
  (a Touchpad section in a VM with none, `screens/m8-0-…`).
  - Apps started by a systemd user service, and possibly by a launcher,
    don't get the variable.
  - The fix applies to the M6 layout watch and the M7 app list too.
- **One row per mouse name.** The VM's mouse is listed twice by Mango under
  one name, and a rule matches by name.
- **Swipes are in their own group, "Touchpad swipes",** just under
  Touchpad, rather than inside the Touchpad group.

## Checks

- **[observed] `scripts/check.sh` passes** (`m8-logs/check.log`).
  - **gm-core: 187.** New tests: `pointer.conf` both ways (every setting);
    the main config, then the page's file; device rules; the laptop's
    devices and the VM's double mouse; swipes changed, set to nothing,
    back to the default and saved; mouse-button and scroll changes; every
    swipe choice has words.
  - **gm-system: 44.** `pointer.conf` written whole.
  - **UI: 119**, 6 new:
    - each setting writes `pointer.conf` and is read back;
    - sections follow the devices: a laptop, the mouse unplugged, a
      desktop with keyd, nothing to point with, the list unreadable;
    - a mouse's own speed and acceleration, and back;
    - a swipe changed, set to nothing, and back (no change left);
    - the Try it words;
    - Move the window changed with a click (a plain click refused) and
      Super+scroll changed with a scroll, plus the swipe row's subtitle.

    The AI-off walk passes with the page in it.
- **[observed] Step 0** (`step0-vm.log`): Mango parsed every
  `pointer.conf` line, including a `device_rule`, and reported a bad one.
- **[observed] The build VM**, installed-style (this tree, VM-only
  autologin), with real clicks.
  - **How the VM was driven:** QEMU's monitor drove a USB mouse that was
    hot-plugged for the test. The VM's own mouse and a USB tablet are
    absolute, and neither the monitor nor VNC moved them in this headless
    VM (buttons arrived, motion didn't). The setup gave that USB mouse its
    own flat speed in the page's file, so the monitor's moves land where
    meant (`vm-2-reapply.log`).
  1. **Mango re-applies at once** (`vm-2-reapply.log`): the whole config
     parsed; the USB mouse's rule showed `"matched": true` straight after
     the file was written.
  2. **The page in the session** (`vm-1-page.log`,
     `screens/m8-1-page.png`):
     - no Touchpad section (no touchpad in the VM);
     - Mouse, and Each mouse with keyd's pointer, the VM's mouse (once),
       the hot-plugged mouse ("Its own speed and acceleration", read from
       the file) and tablet;
     - **started without Mango's variable:** the same after the fix.
  3. **The page's own clicks** (`vm-3-page-clicks.log`):
     - **natural scrolling on** wrote `mouse_natural_scrolling=1`, and the
       wheel turned up then scrolled the page down at once;
     - **the tablet's own settings** wrote its `device_rule`, and Mango
       showed `"matched": true`;
     - **middle-click paste off** wrote `disable_middle_paste=1`, and
       Mango parsed it;
     - **the tablet unplugged** (`device_del`): its row went within two
       seconds (`screens/m8-2-…`);
     - **the wheel over the unfocused Scroll speed slider** scrolled the
       page and left the slider at 1.0×;
     - **Try it** (`screens/m8-3-try-it.png`): "Left click", "Double
       click", "Right click", "Scrolled down 3" (the wheel turned up, with
       natural scrolling on).

     The first three clicks in the log missed: I read a screenshot shown
     at 0.4 scale as 0.5. The setup was redone, and later positions came
     from full-size screenshots.
  4. **A swipe changed** (`vm-5-swipe.log`): `shortcuts.json` written as
     the page writes it (four fingers up: overview → toggle overview), then
     `--apply-shortcuts`. Result: `gesturebind=NONE,up,4,toggleoverview`,
     the old line gone, and the whole config parsed. The page's swipe
     section itself isn't shown in the VM (no touchpad); the UI test covers
     it.
  5. **Move the window, Alt+drag → Super+drag, on the shortcuts page**
     (`vm-4-mouse-binding.log`, `screens/m8-4…6`):
     - the Mouse group has edit buttons, and the swipes read "Change it in
       Mouse & touchpad";
     - a plain click in the dialog was refused;
     - Super held (QEMU's keyboard, through keyd) with a click gave
       `mousebind=SUPER,btn_left,moveresize,curmove`, and the row says
       "Changed. Gimbal's: Alt+Left mouse button";
     - holding Super for a click didn't open the launcher (keyd's tap);
     - **on a floating window, Alt+drag left it where it was, and
       Super+drag moved it 96,48 each time.**
     - **On the tiled window**, drags were unreliable with the default
       Alt+drag too: one Super+drag floated it and it followed the pointer,
       then dropped back into its tile; later drags didn't start. That's
       Mango's handling of a tiled window dropped back into its tile, not
       this change; it's noted for the Mango work.
  - Afterwards the VM is back on gimbal-nix `0bbc7e6` (0.16.0), with the
    test files and USB devices removed, and powered off
    (`deploy-normal.log`).
- **Not checked:**
  - **A touchpad:** anything that needs a touchpad's feel (speed, tap,
    two-finger right-click, off while typing, swipes) is for the laptop.
  - **Pointer speed and acceleration as felt.** Mango's match was seen,
    not the feel.
  - **Middle-click paste really off** in an app. The line was written and
    parsed.
  - **Left-handed.**
  - **The page's swipe choices in a real session** (no touchpad in the
    VM); the UI test covers them.
  - **The keyring prompt** from the VM-only autologin was cancelled, not
    answered.

## Real hardware (Kyle, on the laptop)

1. **Touchpad:** speed, natural scrolling, two-finger right-click vs. the
   corner, tap and drag; each change felt at once.
2. **Off while typing;** "Off while a mouse is plugged in" with a USB or
   Bluetooth mouse.
3. **A mouse with its own speed** and acceleration off (Each mouse).
4. **A three-finger swipe** changed to something else, used, then put back.
5. **Middle-click paste off:** select text, then middle-click in another
   app (open it after the change).
6. **Super+drag** after changing Move the window on the shortcuts page, then
   Back to default.
