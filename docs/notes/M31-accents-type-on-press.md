# M31: Hold for accents, without the typing delay

Built by Claude, Dec 10, 2026. Kyle: "Build M31 as written". The brief is
`../gimbal-manager-prompts/M31-accents-type-on-press.md`. Logs and
screenshots are in `../gimbal-nix-prompts/m31-logs/`.

Version: Gimbal Manager 0.40.3, RELEASED Dec 10 (Kyle: "Go ahead and release"): tag `v0.40.3` at `f65ce17`; gimbal-nix main=stable=`f18147d` (input bump, CHANGELOG 0.40.3 and "Gimbal OS 0effe2e." under 0.40.2). Kyle's whole system built with it. Binary cache not published.

## Why

On Kyle's desktop, letters with accents (a e i o u s n l c y z, `- ? ! $
" '`) appeared only when the key was let go: M7 held them back to tell a
tap from a hold. Turning "Hold a key for accents" off made typing feel
right again.

## What was built

### gm-core: `accents.rs`

- **TP1:** a plain key with alternatives is sent pressed **and** released
  on the press, the timer starts, and its real release is swallowed. The
  app never sees the key held, so it never repeats it under the popup.
- **`Output::Replace { delete, text }`** in place of `Commit`: the plain
  letter to remove and the alternative to type.
- **Picks:** Space/Enter and 1–9 → `Hide` + `Replace`. Choosing the plain
  letter itself (← back to it, then Space) → `Hide` only.
- **Esc** → `Hide` only; **any other key** → `Hide`, then that key. The
  plain letter is already in the field.
- **TP4:** another key while one is held only stops the timer; nothing
  was held back, so there's nothing to flush.
- **TP5:** `reset()` (the field went away) stops the timer or closes the
  popup and types nothing.
- The module comment says how it works now.

### gimbal-accents: `main.rs`

- **The surrounding text** is kept from the input method's
  `surrounding_text` event (applied on `done`, cleared on `activate`).
- **`delete_length` (TP3)**, a plain function:
  - no surrounding text from the app → the letter's length;
  - the text just before the cursor is the letter, nothing selected → its
    length;
  - otherwise (the cursor moved, the text changed, a selection, an offset
    that isn't on a letter's edge) → nothing is deleted and the popup just
    closes.
- **Replace** = `delete_surrounding_text(n, 0)` + `commit_string` +
  `commit(serial)` in one commit. Mango relays both
  (`~/mango/src/ext-protocol/text-input.c`), and text-input-v3 applies the
  delete before the insert.
- **The journal:** "replaced the letter typed" or "kept the plain letter
  (the cursor moved)". It never logs the letters themselves.

## Different from the brief, or found while building

- **The live checks ran on a private headless Mango** (`~/mango/build-local/mango`,
  `WLR_BACKENDS=headless`, output HEADLESS-1, every command through
  `mango-prompts/tools/nested-run`, with private XDG folders, runtime
  folder and D-Bus), not the build VM. Kyle, at the release: "now that
  we're on the real gimbal os we don't need to test in a VM".
  - Keys were sent with `wtype`. Mango hands keys from another client's
    virtual keyboard to the input method's grab
    (`get_keyboard_grab`, which skips only the input method's own virtual
    keyboard), so `wtype` reaches it there. (M7 found it reached nothing in
    the VM.)
  - Text came back from small GTK 4 (entry, text view) and Qt 6 (line
    edit) test windows that print every change with a timestamp, and from a
    Firefox page that copies its text box into the window title (read with
    `mmsg get all-clients`).
- **TP3's fallback (a BackSpace) wasn't needed:** every app tried applied
  the delete.
- **A capital can't be typed with `wtype`:** its keymap has no Shift
  level, so `-M shift -P e` and `-P E` both reach the field as `e`. The
  capital rules are covered by the gm-core test (`E` → `É`). Kyle's
  keyboard check covers the real thing.
- **Once, the first key after the helper started didn't arrive** (in a
  run where the test log was also cut short). It didn't happen again in
  three clean runs, with the old helper or the new one.

## Checks

- **[observed] `scripts/check.sh` passes** (`m31-logs/check.log`). The UI
  tests ran on a private headless Mango, and no `gtk4-broadwayd` was left.
  - **gm-core:** the 6 accent tests are rewritten for M31: a tap types on
    the press; hold → Tab, Tab, Space → `Replace(e, ê)`; 1–9; Esc; back to
    the plain letter; another key while held and while open; fast
    overlapping keys; the field going away; capitals; `s` → `ß`; the off
    rules.
  - **gimbal-accents: 1 new:** `delete_length` (cursor at the letter,
    moved, a selection, no surrounding text, multi-byte text before it, an
    offset inside a letter, past the end).
- **[observed] The delay, GTK 4 entry** (`m31-logs/live-checks.log`): each
  key held 150 ms, time from the press to the field changing:

  | | `k` | `e` |
  |---|---|---|
  | installed helper (0.40.1) | 3–4 ms | **154 ms** (on release) |
  | M31 | 3–10 ms | **3–7 ms** |

- **[observed] Holds and picks:**
  - **GTK 4 entry:**
    - hold e, Tab, Tab, Space → `ê`;
    - Esc → `e`;
    - 3 → `ê`;
    - hold s, Space → `ß`;
    - hold e, then r → `er`;
    - e and r overlapping → `er`;
    - Tab and Space while e is still held → `è`;
    - `word` selected, then hold e and Space → `é`.
  - **GTK 4 text view:** `xê`, `aß`, Esc keeps `o`. The buffer reports the
    delete and the insert as two changes; the result is right.
  - **Qt 6 line edit:** `xê`, `aß`, Esc keeps `o`, as one change each.
  - **Firefox 161:** `k`, a tap of `e`, `xê`, `aß`, 1 → `á`, Esc keeps
    `o`, `er`. The popup opens with `cafe` already in the box
    (`screens/popup-ff.png`), and Tab moves to `è` (`screens/after-ff.png`).
- **Not checked:**
  - Chromium and Electron (none installed; they need the IME flags
    anyway, M7 HA7).
  - The cursor moving while the popup is open (TP3's "kept the plain
    letter"): only the function's test.
  - A real keyboard and Shift on Kyle's desktop.

## Real hardware (Kyle, on the desktop)

1. After the update, turn "Hold a key for accents" back on and type
   normally: no delay, the same feel as with it off.
2. Hold vowels in Gimbal Text, Firefox/Zen and the Claude app; pick with
   Tab and Space, 1–9 and Esc; Shift for a capital.
3. A long fast sentence: nothing out of order or doubled.
