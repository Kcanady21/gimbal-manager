# M7: Hold a key for accents

Built by Claude, Dec 6, 2026. Kyle's idea during M6; then "Build both as
written" (this and M6b). The brief is
`../gimbal-manager-prompts/M7-hold-for-accents.md`. Logs and screenshots are
in `../gimbal-nix-prompts/m7-logs/`.

Version: Gimbal Manager 0.16.0, released Dec 6 with M6 and M6b (tag `v0.16.0`
at `80d6880`; gimbal-nix `0bbc7e6`).

## What was built

### gm-core: `accents.rs`

- **The table** (HA3): a á à â ä ã å ā æ, c ç ć č, e é è ê ë ē ė ę, i í ì î
  ï ī į, l ł, n ñ ń, o ó ò ô ö õ ø ō œ, s ß ś š, u ú ù û ü ū, y ý ÿ, z ž ź ż,
  and `-` – —, `?` ¿, `!` ¡, `$` € £ ¥ ¢, `"` “ ”, `'` ‘ ’; capitals for
  capitals.
- **The state machine** (HA2): key presses, releases and the hold timer in;
  "pass on", "type this", "show these", "hide", the timer out.
  - **A tap** types the key on release.
  - **Another key while one is held** types the held one first, so order is
    kept.
  - **Held past the delay:** the popup, with the first alternative chosen.
    Tab or → move on, Shift+Tab or ← back, 1–9 pick, Space or Enter type the
    chosen one, Esc the plain key, any other key the plain key and then
    itself.
  - Releases of keys it kept aren't passed on; Ctrl, Alt or Super shortcuts
    are never held back.
- **Where it's off** (HA4): password, PIN and terminal fields; known
  terminal apps; the user's list.
- **`AccentsSettings`** (`~/.config/gimbal/accents.json`): on (the
  default), the per-app list.

### gimbal-accents (new crate, the daemon)

- **A Wayland input method** (input-method-v2, virtual-keyboard-v1,
  xkbcommon).
  - It takes the keyboard only while a text field it may use has focus,
    and lets go when the field goes.
  - Keys go on to the app through a virtual keyboard with the same keymap.
- **The popup** is drawn with cairo and Pango and placed by Mango at the
  text cursor. It's written to shared memory with plain writes (no mmap),
  so the crate has no unsafe code.
- **The focused app** comes from `mmsg get focusing-client`. Mango's
  socket is found in the runtime folder when the variable is missing,
  which it is for systemd's user services.
- **Settings** are read again within a second of a change. Switched off,
  it exits.
- **`$XDG_RUNTIME_DIR/gimbal-accents.status`:** running, unavailable
  (another input method), unsupported, off, stopped.
- **The journal** says when it takes and lets go of the keyboard, and why.
  It never logs the keys typed.

### Gimbal Manager

- **Settings → Keyboard → Accents:**
  - "Hold a key for accents" (on). Switched on, it starts the service.
  - "Off in these apps", adding from the apps open now (terminals aren't
    offered: they're always off).
  - A note when it isn't running, or another input method has it.

### gimbal-nix

- `desktop/accents.nix`: the `gimbal-accents` user service, with the
  graphical session, restarted on failure, `mmsg` on its path.
- The gimbal-manager package builds `gimbal-accents` (libxkbcommon added).

## Different from the brief, or found while building

- **cairo and Pango instead of tiny-skia and a font rasteriser.**
  - fontdue was tried first. It brings a Zlib-only crate (not on the
    allowed licence list) and ttf-parser, declared unmaintained in 2026
    (RUSTSEC-2026-0192), and cargo deny refuses both.
  - cairo and Pango are already in the tree through GTK, and Pango's font
    fallback covers every accented letter.
- **Off stops the daemon by itself** (it exits within a second); on starts
  it with `systemctl --user start`.
- **Found in the VM, fixed:**
  - **The second keyboard grab read an empty keymap:** Mango hands each
    grab a duplicate of the same file, which shares the read position. It
    now reads from offset 0.
  - **The virtual keyboard always gets the keymap.** If there's ever no
    virtual keyboard, it lets go of the keyboard, so typing never stops.
  - **The focused app came back empty** under systemd: Mango's socket is
    now found by itself.
- **The first alternative is chosen when the popup opens,** so Tab, Tab
  lands on the third choice: é → è → ê.

## Checks

- **[observed] `scripts/check.sh` passes** (`m7-logs/check.log`).
  - **gm-core: 6 new:** the table; a tap; hold, Tab, Tab, Space; digits,
    Esc, arrows, another key; fast typing keeps its order; capitals and the
    off rules.
  - **gimbal-accents: 1:** the popup's picture (the chosen cell, the
    background, a letter drawn, the scale).
  - **UI: 1 new:** the switch, the note, the per-app list (terminals not
    offered), add and remove.
  - cargo deny passes (after the fontdue swap).
- **[observed] The build VM, real key presses** (QEMU's keyboard through
  its monitor; the VM's layout is Workman). In Gimbal Text, `vm-3-accents.log`,
  `screens/`:
  - the daemon started and took the keyboard for Gimbal Text, named by its
    app ID;
  - **typing still works** while it holds the keyboard: taps go through,
    and a held key without alternatives repeats;
  - **holding e** opened `e é è ê ë ē ė ę` at the text cursor
    (`m7-8.png`);
  - Tab, Tab, Space typed ê; Shift held then Enter typed É; 3 typed ê; Esc
    typed e; another letter typed e and then itself (`m7-10.png`);
  - **Ghostty:** off (the field said terminal); holding e repeated
    (`m7-12.png`);
  - **Gimbal Text on the per-app list:** off; holding e repeated
    (`m7-13.png`); off the list again: back on, with Tab and Space typing è
    (`m7-14.png`);
  - **switched off:** the daemon ended and the status says off.
  - Afterwards the VM is back on gimbal-nix `d07cda2`, its test files
    removed.
- **Not checked:**
  - **Another input method running** (Fcitx 5 isn't in the VM): the
    "unavailable" path is only in the code and the UI test's note.
  - **A password field:** the rule is tested, not seen in the VM.
  - **Firefox, Chromium and Qt apps:** only GTK (Gimbal Text, Ghostty) in
    the VM.
  - **A game** with a chat box.

## Real hardware (Kyle, on the laptop)

1. Hold vowels in Gimbal Text, Firefox and a chat app; Tab and Space, 1–9,
   Esc.
2. Type fast in a long sentence: nothing out of order, nothing lost.
3. A terminal: no popup.
4. A game with a chat box; add it to "Off in these apps" if the popup gets
   in the way.
5. Switch it off and on in Settings → Keyboard.
