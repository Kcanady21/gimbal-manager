# M20: Settings → Appearance

Built by Claude, Dec 7, 2026. Kyle: "Build as written" (AP2 and AP6 as
written). The brief is `../gimbal-manager-prompts/M20-appearance.md`. Logs and
screenshots are in `../gimbal-nix-prompts/m20-logs/`.

Version: Gimbal Manager 0.29.0, released Dec 7 (Kyle: "Release 0.29.0"): tag
`v0.29.0` at `55e6e80`; gimbal-nix main=stable=`9800dbd`, with `f25f732`
(the fonts and Mango's source line), and `m20-logs/relock.log`,
`deploy-release.log` and `publish-cache-9800dbd.log`.

## What was built

- **gm-core `appearance.rs`:**
  - font names both ways ("Adwaita Sans 11" ↔ face and size);
  - `button-layout` both ways (Minimize, Maximize, side; other parts kept on
    their side);
  - `appearance.conf` both ways, keeping lines it doesn't write;
  - the `environment.d` file's text;
  - the Xcursor format: the image nearest a size, checked against broken
    files;
  - pointer theme names in words ("Bibata-Original-Amber-Right" →
    "Original, amber, for the left hand");
  - Noctalia's answers in words; the wallpaper's file name without a Nix
    store hash;
  - every line of words.
- **gm-system `appearance.rs`:**
  - the GSettings keys (checking the schema first), and resetting them;
  - pointer themes found in the icon folders, with previews;
  - the person's fonts (`fc-scan` for their names), copying, removing,
    `fc-cache`;
  - the two files written whole or removed;
  - `noctalia msg theme-mode-get`, `color-scheme-get`, `wallpaper-get`, and
    `settings-open appearance|wallpaper`.
- **Settings → Appearance** (`appearance_page.rs`), after Displays, and
  `--appearance`:
  - **Style** (Noctalia's, read only):
    - **Light or dark**, **Colors**, **Wallpaper** (with a small picture);
    - **Change style…** and **Change wallpaper…** open Noctalia's settings
      there;
    - read with `noctalia msg` off the main thread, each time the page is
      shown and whenever the window comes back to the front.
  - **Fonts:** Interface, Documents, Monospace (GTK's font dialog), and
    **Back to Gimbal's fonts** when any differs.
  - **Your fonts:** **Add fonts…** (`.ttf`, `.otf`, `.ttc`, `.otc`) into
    `~/.local/share/fonts`, each with Remove; a note that open apps see them
    when they start again.
  - **Pointer:** every installed pointer theme with a preview of its arrow;
    Gimbal's first, marked "(Gimbal's choice)", and the one in use checked.
    Choosing one writes Mango's file, GSettings and the X11 file; choosing
    Gimbal's takes all three away.
  - **Title bar buttons:** Minimize, Maximize, and Buttons on the right/left.
  - All of it is the person's own: no password.
- **gimbal-nix `f25f732`:**
  - `desktop/fonts.nix`: `adwaita-fonts`, and Adwaita Sans and Mono first in
    fontconfig's sans and monospace defaults (DejaVu after; serif
    unchanged);
  - `desktop/mango.nix` sources `~/.config/mango/appearance.conf` after
    `accessibility.conf`.

## Different from the brief, or found while building

- **Style follows Noctalia without leaving the page.** The brief only
  read the style when the page was shown. Now it is read again whenever
  Gimbal Manager's window comes back to the front, so returning from
  Noctalia's settings updates the rows (seen in the VM).
- **Choosing a pointer no longer makes the page jump.** The first build
  rebuilt every pointer row on each change, and the page scrolled. Now only
  the check moves, unless themes were added or removed. The person's fonts
  work the same way.
- **The wallpaper's name** came out as Noctalia gives it, with the Nix
  store hash. It's now "gimbal-wallpaper.png".
- **Adwaita's pointers are listed too.** The Adwaita icon theme has a
  `cursors` folder, so it counts as a pointer theme. That makes 14 in the
  VM, not 12.
- **Noctalia's Theme Mode needs "Confirm Reset"** to go back to Gimbal's
  default after a change in its settings. This only mattered for cleaning
  up the VM.
- **One gimbald test failed once** in the first `check.sh` run
  (`imports_stay_rooted_while_their_generation_exists`: "Gimbal is already
  making a change"). It's a timing race between two quick jobs in a test
  that M20 doesn't touch. It passed on the next two runs
  (`check-run1-gimbald-flake.log`).

## Checks

- **[observed] `scripts/check.sh` passes** (`check.log`).
  - **gm-core: 275 (5 new):**
    - font names;
    - button layouts both ways (GTK's default, left, macOS style, unknown
      parts);
    - `appearance.conf` and the X11 file;
    - Xcursor from Bibata's real 24 px arrow (`tests/fixtures/xcursor`)
      and broken files;
    - theme, Noctalia and wallpaper words.
  - **UI: 156 (1 new):**
    - the page from the stand-in (Style, Noctalia's buttons, pointers with
      Gimbal's first and checked);
    - a font changed through its button and back to Gimbal's;
    - a font added (another file skipped) and removed;
    - Amber chosen (the three files and the key), and back;
    - Minimize off, left, and back;
    - a failed change saying so;
    - Noctalia not running;
    - the AI-off walk.
- **[observed] Step 0** (`step0-laptop.log`, `step0-vm.log`,
  `step0b-vm.log`, `screens/font-*`, `pointer-*`, `noctalia-*`).
- **[observed] The build VM** (this tree, gimbal-nix with `fonts.nix` and
  the source line, autologin; screenshots in `screens/m20-*`):
  1. **Fonts installed** (`vm-1-fonts.log`): `fc-match sans-serif` and
     "Adwaita Sans" give Adwaita Sans, monospace gives Adwaita Mono, serif
     stays DejaVu Serif. The page (`m20-1`) is in Adwaita Sans.
  2. **Fonts from the page** (`vm-2-page-fonts.log`):
     - Interface set to Liberation Serif 13 in GTK's font dialog changed the
       app at once (`m20-3`);
     - Back to Gimbal's fonts left the key at its default (no user value);
     - **Add fonts…** opened Gimbal Files' picker with the Fonts filter
       (`m20-4`);
     - Inter added: copied, listed as "Inter (Inter.ttc)", fontconfig knew
       its 36 faces (`m20-5`);
     - after the app started again its font dialog offered Inter (`m20-6`);
     - Remove took it away (0 faces).
  3. **Pointer** (`vm-3-pointer.log`):
     - previews right for all 14 (`m20-2`);
     - Original, amber: the three files and the key, and the pointer amber at
       once over the app and over Noctalia's bar (`m20-7`);
     - after a reboot the session had `XCURSOR_THEME=Bibata-Original-Amber`
       and an X11 app (xeyes) showed it (`m20-12`);
     - back to Gimbal's: both files gone, the key at its default, the
       pointer white (`m20-13`).
  4. **Title bar** (`vm-4-buttons.log`):
     - Minimize off took it away from the app's own header at once;
     - On the left gave `close,maximize,appmenu:`, and Gimbal Text and Gimbal
       Manager both showed Close and Maximize on the left (`m20-8`);
     - back to the right with Minimize gave Gimbal's layout.
  5. **Style** (`vm-5-style.log`):
     - the rows matched `noctalia msg` (Dark, "Built in: Noctalia",
       gimbal-wallpaper.png);
     - Change style… and Change wallpaper… opened Noctalia there (`m20-9`,
       `m20-11`);
     - Light in Noctalia showed "Light" when the page was opened; Noctalia's
       reset to dark showed "Dark" as soon as Gimbal Manager's window was
       active again (`m20-10`).
  - **Afterwards** (`restore.log`):
    - the person's keys at their defaults; test fonts and files removed;
      Noctalia back to dark with no override;
    - the test mouse unplugged;
    - the VM back on gimbal-nix `dc4c38c` (its 0.28.0 system, no failed
      units);
    - synced and powered off; SSH stopped answering.
- **Not checked:**
  - **Zen, Electron and Qt apps** with the new fontconfig defaults. None
    were set up in the VM.
  - **A Flatpak app's fonts** (Flatpak shares the host's fonts folder).
  - **Pointer themes the person installs** in `~/.local/share/icons`. The
    page lists them the same way; only the system's were seen.

## Real hardware (Kyle, on the laptop)

1. After the update, apps use Adwaita Sans (not DejaVu).
2. Appearance shows Dark, "From your wallpaper" and the wallpaper.
3. Try a pointer style, then Gimbal's again. X11 apps follow at the next
   login.
