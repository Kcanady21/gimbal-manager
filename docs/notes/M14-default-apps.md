# M14: Settings → Default apps

Built by Claude, Dec 7, 2026. Kyle: "Build as written" (DA3 and DA5 as
written). The brief is `../gimbal-manager-prompts/M14-default-apps.md`. Logs
and screenshots are in `../gimbal-nix-prompts/m14-logs/`.

Version: Gimbal Manager 0.23.0, released Dec 7 (Kyle: "Release 0.23.0"): tag
`v0.23.0` at `f67e21a`; gimbal-nix main=stable=`0561fd2` (input bump only) with
`m14-logs/deploy-release.log`, `publish-cache-0561fd2.log`.

## What was built

### gm-core: `defaults.rs`

- **The kinds** (DA1), in the page's order: Web browser, Email, Folders,
  PDFs, Images, Music, Video, Text files. Each has a main type (the one its
  row shows, DA4), fixed types, and prefixes that take every known type
  starting with them (`image/`, `audio/`, `video/`, `text/` without
  `text/html`).
- **`mimeapps.list` as text:** the `[Default Applications]` section read;
  types taken out (for `mango-mimeapps.list`, and for the stand-in); an app
  made the default for types, as GIO writes it.
- **A `Snapshot`** of everything the page shows: the apps, which apps can
  open each type, what opens each type now, Gimbal's list, the person's,
  the desktop's (`mango-mimeapps.list`), and descriptions.
  - `stand_in` decides as GIO does, from plain data, for the tests.
  - `offered`: a kind's apps, by name. The web needs both `http` and
    `https` (DA3). Hidden apps (`NoDisplay`) only when they're already the
    default.
  - `to_set`: the kind's types the picked app opens (DA3).
  - `kind_state`: "Some types still open in Gimage" when types someone
    chose for (Gimbal or the person) open elsewhere.
  - `type_list` and `matches` for Other file types (DA5).

### gm-system: `defaults.rs`

- **`read`:** GIO's apps (`AppInfo::all`, their types, `should_show`),
  `all_for_type` and `default_for_type` for every known type, the type's
  description, and the three lists (Gimbal's from the system config
  folders).
- **`set`** (`set_as_default_for_type`) and **`reset`**
  (`reset_type_associations`): the person's `~/.config/mimeapps.list`.
  Both take the types out of `~/.config/mango-mimeapps.list` if it names
  them, since it would win (DA2).

### Gimbal Manager: `defaults_page.rs`

- **Settings → Default apps**, after Time & language, and
  `--default-apps`.
- **One drop-down per kind**, with "(Gimbal's choice)" after Gimbal's app,
  and the mixed line as its subtitle. A kind with no app says "No app
  installed can open these" with no drop-down.
- **Other file types…**: every type with an app, by description with the
  type underneath, a search box, a drop-down each, and an undo button when
  the person changed that type.
- **Back to Gimbal's choices**, shown only when something was changed,
  after a question.
- **Live while shown** (DA6): the folder holding the person's list is
  watched, and so is GIO's list of installed apps. A burst of changes reads
  once, 300 ms after the last.
- **The closed drop-down shows the app's name alone.** "(Gimbal's choice)"
  is in the open list, with a check on the chosen app. In the VM the whole
  words were cut off ("Zen Browser (Gimbal'…").
- **Picking Gimbal's own app takes the person's line away** instead of
  writing one (`split_pick`), so they follow Gimbal's choice if it changes
  later and Back to Gimbal's choices goes away. Found in the VM: picking
  Gimage wrote 27 lines.
- A pick is saved after the drop-down finishes its own change: filling the
  page again replaces its list, and doing that inside its signal gave a
  GObject warning.

### Also

- **serde_json 1.0.151 → 1.0.157.** `cargo deny` refused 1.0.151 under two
  advisories published since 0.22.0 (RUSTSEC-2026-0649, RUSTSEC-2026-0650).
  The pin in `Cargo.toml` moved, and `Cargo.lock` changed only that crate.

## Different from the brief, or found while building

- **The tests' stand-in is a folder of plain files**, not scratch
  `XDG_CONFIG_HOME`/`XDG_DATA_DIRS` with real `.desktop` files. GLib reads
  those folders once per process, and every UI test shares one process.
  The stand-in decides as GIO does (`Snapshot::stand_in`), and the VM checks
  ran the real GIO path. The person's real files are never touched.
- **Picking Gimbal's own app clears the person's line** (above). This is not
  in the brief.
- **A browser's own "make default"** (`xdg-settings set default-web-browser`)
  writes the same `~/.config/mimeapps.list`, plus `about` and `unknown`
  links. The page sees it. Back to Gimbal's choices clears those too.
- **Apps in `~/.local/share/applications` aren't offered for their file
  types** until that folder has a `mimeinfo.cache` (GLib 2.90 in the VM).
  - GIO could start such an app by its id. Its `MimeType` was only counted
    once a cache was there (`step0b-vm.log`).
  - Gimbal's own installs go through Nix or Flatpak, which both keep the
    cache, so this only affects menu entries added by hand or by a vendor's
    install script (P6d's sandbox records them).
  - The VM checks used a cache written by hand. A follow-up could run
    `update-desktop-database` on that folder after a sandbox install.
- **A web app that opens `https` but not `http`** isn't offered for Web
  browser. If it's what opens links anyway (the only one left), the row
  shows it.
- **Text files' extra types** are a fixed list (JSON, XML, YAML, TOML,
  JavaScript, SQL, shell scripts) plus every `text/*` type but HTML.
- **`xdg-open` needs the session's display variables.** Over SSH without
  `WAYLAND_DISPLAY` it fell back to a terminal-browser list. With them it
  opened the chosen app. Inside the session they're always set.

## Checks

- **[observed] `scripts/check.sh` passes** (`m14-logs/check.log`).
  - **gm-core: 234 (13 new).** Parsing `mimeapps.list`; removing and
    setting types with the other sections kept; the stand-in deciding as
    GIO does (desktop list, then the person's, then Gimbal's, skipping
    removed apps); kinds and their types; the web's both-or-none; hidden
    apps; a pick moving only the types the app opens; the mixed words;
    Gimbal's choice, changes, picking Gimbal's own app; a kind with no app;
    Other file types by description and search.
  - **UI: 143, 5 new:**
    - Gimbal's choices with "(Gimbal's choice)", the web without a
      https-only app, no hidden app, Email without a mark, Music and Video
      with no app; the AI-off walk on the page;
    - Zen for Images moving PNG and JPEG and not HEIC, with the desktop
      list's line taken away, then Gimage giving them back, Vim for Text
      files, and Back to Gimbal's choices;
    - a failed save saying so and changing nothing;
    - Other file types: search, a change, the undo button, no match;
    - a change made elsewhere, an app installed and one removed while
      shown.
  - The first run failed only in `cargo deny` (serde_json, above;
    `check-first.log`).
- **[observed] Step 0** (`step0-vm.log`, `step0b-vm.log`): GIO's set and
  reset; `xdg-mime` follows them; `xdg-settings` writes the same file; the
  `mimeinfo.cache` finding.
- **[observed] The build VM** (the page from the session, a test app
  `M14 Test Browser` that logs what it's asked to open):
  1. **The page** (`screens/m14-2` before the name fix, `m14-3` after): Gimbal's choices, the name
     alone in the row, "(Gimbal's choice)" in the list, Music and Video
     without a drop-down. The VM's login-keyring prompt came up and was
     cancelled.
  2. **Web browser → the test app** (`vm-1-web.log`, `screens/m14-4`):
     `http`, `https` and `text/html` set; `application/xhtml+xml` stayed
     with Zen and the row said "Some types still open in Zen Browser".
     `gio open`, the portal's `OpenURI` (what sandboxed apps use) and
     `xdg-open` all went to the test app.
  3. **Changed elsewhere** (`vm-2-elsewhere.log`, `screens/m14-5`):
     `xdg-settings` set Zen back while the page was shown, and the row
     followed by itself.
  4. **Images → Zen** (`vm-3-images.log`, `screens/m14-7`): the 7 image
     types Zen opens; HEIC and 19 others stayed with Gimage, and the row said
     so. Noctalia's Annotator (hidden) wasn't offered.
  5. **PDFs → the test app, then the app removed** (`vm-4-pdf-removed.log`,
     `screens/m14-9`): `xdg-open` on a PDF went to it. With its file
     removed, PDFs went back to Zen and the web list lost it, while shown.
  6. **Other file types** (`vm-5-other-types.log`, `screens/m14-11`,
     `m14-13`): "nix" found "Nix source code"; Vim (offered through GIO's
     text/plain parent) set for it alone; undo left no line in either
     section.
  7. **Back to Gimbal's choices** (`vm-6-go-back.log`, `screens/m14-15`,
     `m14-16`): asked first; the file kept no defaults; the button went
     away.
  8. **`mango-mimeapps.list`** (`vm-7-mango-list.log`, `screens/m14-17`):
     a line there won (GIO and the page both showed Zen); picking Gimage
     took that line away.
  9. **After the fixes** (`vm-8-gimbals-own.log`, `screens/m14-20`,
     `m14-21`): the check on the chosen app; picking Gimage gave the 27
     types back instead of writing them.
  - Afterwards: the test app, the files and the test mouse removed, the VM
    back on gimbal-nix `ecc213d` (0.22.0) (`restore.log`,
    `deploy-normal.log`), synced and powered off; SSH stopped answering.
- **Not checked:**
  - **Gimbal Files' "Always use for …"** in the VM. It calls the same GIO
    function as `gio mime` (read in its `openwith.rs`), and the page's
    watch saw `xdg-settings` and hand edits.
  - **A Flatpak from the Store.** The test app was a menu entry with a
    cache written by hand; Flatpak's exports keep their own cache.
  - **The laptop** didn't answer SSH on Dec 7.

## Real hardware (Kyle, on the laptop)

1. Settings → Default apps shows what's chosen, including anything changed
   before through Files.
2. Images or PDFs set to another app (if one is installed), opened from
   Files, then Back to Gimbal's choices.
