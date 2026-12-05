# P5c: one page per app

Built by Claude, Dec 5, 2026 (Kyle: "Build it as written"). Brief:
`../gimbal-manager-prompts/P5c-one-page-per-app.md` (G1–G15). Decisions D13
and D15 are in `../gimbal-nix-prompts/GIMBAL-OS-ARCHITECTURE.md`. Evidence is
in `../gimbal-nix-prompts/p5c-logs/`. No gimbal-nix change was needed.

## What changed for the user

- **Every app appears once:**
  - in search results;
  - in the new "Browse" categories;
  - in "Installed by you", where a NixOS app and its Flatpak installed
    together are one row, "NixOS and Flatpak".
- **Opening an app shows its page.** The page has its icon, name,
  developer and summary, Flathub's screenshots, "Ways to install", and
  "About".
- **"Ways to install"** lists each kind in D13 order, the first marked
  "Recommended": NixOS (or "NixOS, set up by Gimbal" for a recipe), `.deb`,
  AppImage, Flatpak.
  - Expanding a row shows its details: the package, a recipe's changes,
    Flathub's verification, download size and what the Flatpak can reach.
  - **Install** starts straight away; the page is the confirmation.
  - **Switch to this** installs the other kind, then removes the old one,
    in one progress dialog. **Install both** is offered too.
  - Installed kinds have **Open**, **Update** and **Remove**.
- **Removed from search:**
  - the three install dialogs: the NixOS-or-Flatpak choice, the recipe's
    "Set up?" and the NixOS "Install?";
  - the "Also installed as …" notes.
- **Unchanged:** a double-clicked `.deb`, AppImage or `.flatpakref` keeps
  its own preview (G1).

## How it's built

- **gm-core `catalog` (G14).** `CatalogApp` gains:
  - the description as `Block`s (paragraphs, lists) of `Span`s (text,
    emphasis, code). Translated paragraphs (`<p xml:lang>`) are skipped, and
    nested lists are flattened;
  - screenshots: the thumbnail closest to 752 px plus the full image, with
    the `type="default"` one first;
  - categories, the bug tracker, and the newest release's date
    (`timestamp`, else `date`).

  A real 30-app slice of Flathub's catalog is the new fixture
  (`crates/gm-core/testdata/flathub-sample.xml`).
- **gm-core `search`:**
  - `Thing` (one installed thing by kind) and `Have` (`apps.json` plus
    Flatpak's list);
  - `installed_apps` groups things that are the same app (F12, plus G3:
    an imported `.deb` or AppImage joins the app its hand-list attribute
    names, looked up by `Index::apps` / `Index::appimages`). Never on the
    name alone;
  - `with_imports`, `app_for_package`, `for_category` and `Category`;
  - `NixKind` gains `homepage`, `pname` and `main_program` from the
    package list.
- **gm-core `page`.** The whole page as data: kind rows with `State`
  (`NotInstalled`, `Installed`, `UpdateAvailable`) and `Button` (`Install`,
  `SwitchTo`, none), the details, the comparison line, and "About". The UI
  only draws it.
- **gm-system:**
  - `screenshots` (G10): `curl` as the user, only from
    `https://dl.flathub.org/` (`--proto =https`, `--max-filesize 10M`,
    10 s);
    - cached in `~/.cache/gimbal-manager/screenshots/` under an FNV-1a
      name, capped at 100 MB with the oldest removed first;
    - a partial download never stays.
  - `desktop` (G7): a desktop file by name (`krita.desktop`,
    `org.kde.krita.desktop`) or by its `Exec` program. No match means no
    Open button.
- **gm-ui:**
  - the Apps tab is an `AdwNavigationView`: the list is its root, and app
    and category pages are pushed (G2);
  - `app_page.rs` draws the page and browsing;
  - `apps_page::run_switch` runs a switch's install and removals under one
    progress dialog;
  - `draw` lists `installed_apps`. Before the index is ready it lists each
    thing as before.

## Checks

- **[observed] `scripts/check.sh` passes.** fmt, clippy `-D warnings`, all
  tests (gm-core 89, gm-system 21, gimbald 15 session tests, UI 44
  headless), the release build, and `cargo deny`.
- **New and changed tests:**
  - **gm-core:**
    - every page field from the real sample;
    - dates, nested lists and screenshots without thumbnails;
    - one row per app: a `.deb` and an AppImage joining their app, a
      translated app alone, and a same-name `.deb` not joining;
    - category order;
    - page model: every button state, switching, a recipe, imports, and
      a NixOS-only app.
  - **gm-system:**
    - the screenshot cache against a local HTTP server: downloads once,
      refuses other hosts, leaves nothing on failure, and the cap removes
      the oldest;
    - the desktop-file lookup.
  - **UI (headless):**
    - a result opens its page, installs the recommended kind, and Open
      starts its desktop file;
    - back keeps the search;
    - switching kinds works, and a failed switch removes nothing;
    - two kinds installed show as one row;
    - "More from NixOS" opens a page;
    - recipes;
    - browsing a category;
    - a missing screenshot hides the section.
  - **Existing test changed:** installing VS Code from its `.deb` after its
    NixOS version used to give two rows. It now gives one, "NixOS and
    .deb" (G12).
- **[observed] Measured** against the real catalog (52.5 MB, 3,381 apps)
  and package list on Kyle's desktop, release build:

  | What | Result | Target |
  |---|---|---|
  | First catalog parse | 0.200 s | — |
  | Cached load | 0.013 s (cache 8.05 MB) | under 0.3 s, so one cache file is enough |
  | An app page opening (before screenshots) | 2.2–2.6 ms | under 100 ms |
  | A category page opening | 0.8–2.3 ms | — |
  | Filling the largest category's rows (Utilities, 961), added 40 per turn | 0.8 s | — |

- **[observed] Build VM, the real app on Broadway** (installed-style
  `gimbal` config with Gimbal Manager from this tree, VM-only, not
  committed; `p5c-logs/screens/`, `deploy-installed-style*.log`):
  - **Browse** shows the ten categories above "Installed by you"
    (`vm-1`). "Games" lists 800 apps, verified developers first (`vm-6`).
  - **Search "krita"** gives one row, "NixOS · Flatpak" (`vm-2`).
  - **Krita's page:**
    - NixOS 6.0.4.1 "Recommended" and the Flatpak 5.3.5;
    - Flathub's description, links, "Open source (GPL-3.0-only)" and
      "Last updated Nov 25, 2026";
    - real screenshots downloaded from `dl.flathub.org`: eight in the
      cache, shown in the carousel with dots (`vm-4`);
    - with the screenshot folder unusable, the section simply isn't there
      (`vm-5`).
  - **Found and fixed, a real bug:** the first run showed Krita's page
    without description, screenshots or dates (`vm-3`). The catalog cache
    from 0.4.x was reused because Flathub's file hadn't changed, so its size
    and time still matched. The cache key now has a format number, and an
    older cache is read again. The VM confirmed it: its 2.1 MB P5b cache was
    replaced by the 8.06 MB format-2 one on the first start. A test covers
    it.
  - **Found and fixed:** "Recommended" and the buttons were in the wrong
    order. An expander row puts each new suffix to the left of the earlier
    ones, so they're now added right to left, and the expand arrow shows.
    Checked locally (`local-1`, `local-2`).
  - **Couldn't be done in the VM:**
    - installing, switching kinds and removing from the page through the
      real Flatpak and gimbald.
    - **Why:** the VM's GTK 4.24.1 `gtk4-broadwayd` aborts with
      `append_node_ops: assertion failed: (!reused_node->consumed)`
      shortly after an app page is drawn, and the app exits with it. This
      happened on three runs, with and without screenshots.
    - It's a bug in GTK's Broadway server, not in Gimbal Manager. Broadway
      is only my remote viewer; real sessions draw through Wayland. The
      same build drew the page fine on this desktop's GTK 4.22 Broadway.
      The VM's Broadway also drops repeated icons (row arrows), the same
      node-reuse fault.
    - Forwarding the VM app to the local Broadway over SSH didn't work
      either: texture uploads pass file descriptors.
    - The jobs a page starts are the same ones P5b checked for real in this
      VM: `InstallFlatpak`, `InstallNixpkgs` through gimbald, and
      `RemoveFlatpak`. Only their order in a switch is new, and the
      headless tests cover it. The switch on real hardware is the laptop's
      check 2.
  - **Also noticed:** the VM's running gimbald was still the 0.3.2 process
    from before earlier switches, because `nixos-rebuild` doesn't restart
    it. I restarted it for the test.
  - **The VM is back** on its normal `gimbal-vm` config
    (`deploy-restore.log`).

## Not done, or different from the brief

- **No real-hardware run yet.** The four laptop checks in the brief are
  Kyle's after the 0.5.0 update.
- **Category rows are filled in batches** rather than in one go, so the
  page opens at once. A very large category takes about a second to finish
  filling.
- **A recipe's "Installed" doesn't depend on whose it is.** The page treats
  a recipe as installed when it's set up for any account on the computer,
  as the list always did. Only Kyle uses these machines today.
