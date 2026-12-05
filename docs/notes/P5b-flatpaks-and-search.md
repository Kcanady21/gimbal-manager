# P5b: Flatpaks and one search in the Apps tab

Built by Claude, Dec 4, 2026 (Kyle: "Start building P5b"). Brief:
`../gimbal-manager-prompts/P5b-flatpaks-and-search.md` (F1–F16; F14 approved
by Kyle: "Yes, any package"). Decisions D13 and D15 are in
`../gimbal-nix-prompts/GIMBAL-OS-ARCHITECTURE.md`. Evidence is in
`../gimbal-nix-prompts/p5b-logs/`.

Commits (local, not pushed):
- gimbal-manager `0a42e9e` (parts 1–2) and `76cc5a3` (part 3);
- gimbal-nix (see below).

## Part 1: the Flatpak view

- **Flatpak keeps the only record (F1).**
  - `gm_system::flatpak::Flatpak::installed` runs `flatpak list --app
    --columns=application,name,version,branch,arch,origin,installation`, both
    installations, every time.
  - Nothing goes into `apps.json`, and gimbald isn't involved.
  - Apps installed with Bazaar or in a terminal are listed like any other.
- **The `flatpak` command, not libflatpak (F2).** The only Rust bindings,
  `libflatpak` 0.7.0, are built on glib/gio 0.21, and we're on 0.22.11.
  - Every command runs with `LC_ALL=C.UTF-8`, since its output is read.
  - Flags were checked against `flatpak --help` 1.18.4 in the build VM.
  - Real outputs are recorded in `p5b-logs/recorded/` and replayed by the
    tests.
- **The list stays current (F3).**
  - A `gio::FileMonitor` watches `/var/lib/flatpak/.changed` and
    `~/.local/share/flatpak/.changed`. Flatpak touches these on every change,
    and the file exists in the VM.
  - A change re-reads the list after 1 s, once (`flatpak_ui::start`).
- **Rows (F4):** "Flatpak · version X · from DEVELOPER", with "· just for
  you" for user installs.
  - The developer and icon come from Flathub's catalog.
  - Runtimes are never rows.
- **Remove (F5):** `flatpak uninstall --noninteractive -y --system|--user
  APP//…`.
  - The app's files stay unless "Also delete its settings and files" is on
    (`--delete-data`).
  - Then `uninstall --unused` clears runtimes nothing uses.
- **Updates (F6):** `flatpak remote-ls --updates --app`.
  - This joins the Apps tab's check, cached a day in
    `~/.cache/gimbal-manager/flatpak-updates.json`.
  - A cached update that's since been installed is ignored
    (`pending_updates`).
  - Each row gets Update, and "Update all Flatpaks" appears from two updates
    on.
  - "Check for updates" now says "Your apps are up to date." for AppImages
    and Flatpaks together.

## Part 2: installing from Flathub

- **System installation, system Flathub remote (F7).**
  - Install runs `flatpak install --system --noninteractive -y flathub
    app/ID/x86_64/BRANCH`.
  - If Flathub isn't set up: "Flathub isn't set up yet. Gimbal sets it up the
    next time you're online."
- **The preview (F8) shows:**
  - the app, what it is, and the developer (with "· Verified by Flathub");
  - its licence (open source or not);
  - its version and download size (`remote-info`);
  - "What it can reach", from `remote-info --show-metadata` through F8's
    mapping (`gm_core::flatpak::access_lines`).

  Without a network it says so instead of listing access. It never calls an
  app safe.
- **`.flatpakref` files (F9)** open the preview.
  - They're recognised by content.
  - Only Flathub refs are accepted, and runtimes are refused.
  - Gimbal Manager's desktop file and `apps.nix` make it their default app.
- **After an install**, the toast says "NAME is installed." with an Open
  button: the exported desktop file, else `flatpak run ID`.
- **Progress:** Flatpak's `--noninteractive` output has stages but no
  percentages, so the bar pulses and the stage line follows it.

## Part 3: one search

- **NixOS package list (F11):** gimbal-nix's `lib/nixpkgs-packages.nix`.
- **Index (`gm_core::search`):** built from Flathub's catalog
  (`gm_core::catalog`, one streaming pass with quick-xml 0.42), gimbal-nix's
  index and that list.
- **Same app (F12):**
  - by the hand list `lib/flathub-nixpkgs.nix`;
  - or when the homepage (normalised) and the name (the name with spaces as
    `-`, or the id's last part, against pname or mainProgram) agree with
    exactly one top-level package.
  - Never on the name alone.
  - Packages in the index's `needsSetup` (Steam and others needing a NixOS
    module) never get a NixOS kind and never show under "More from NixOS".
- **Ranking:** name, then name prefix, then a word of the name, then
  keywords, ids or attributes, then the summary. Every word must be found.
  Lowercase, with accents folded. At most 50 apps and 20 packages.
- **UI (`search_ui.rs`):**
  - the box sits above "Installed by you", and results replace the lists
    while it has text;
  - each row shows the kinds ("NixOS · Flatpak") and "Installed";
  - an app with both kinds opens the choice (F13), NixOS first;
  - choosing the Flatpak goes on to its preview;
  - "More from NixOS" is collapsed, with Install on each row.
- **F14:** gimbald's `InstallNixpkgs` also accepts any top-level attribute
  in the package list.
  - It records `unfree` and `pname`, and refuses `needsSetup`.
  - `apps.nix` allows exactly the recorded unfree pnames, and refuses
    nested, missing or needs-setup attributes.
- **F15:** installed rows say "Also installed as the NixOS version" or
  "Also installed as a Flatpak".
- **F16:** Bazaar is out of `laptop-apps.nix`.

## Changes from the brief

- **One hand list, keyed by Flathub id** (`lib/flathub-nixpkgs.nix`, 55
  apps), instead of a `flathub` field on each entry of the `.deb` and
  AppImage lists. The `.deb` and AppImage lists key on their own ids, so a
  separate list is simpler and loses nothing.
- **An app's id comes from its install ref** (`app/ID/…`), not `<id>`.
  Flathub's catalog still has `<id>org.kde.kdenlive.desktop</id>` for the
  app `org.kde.kdenlive`; this was found on the real file.
- **The name gimbald records** for a searched package without a hand-list
  entry is its pname (for example "moonlight-embedded"). gimbald doesn't
  read Flathub's catalog.

## Checks

- **[observed] `scripts/check.sh` passes.** It runs fmt, clippy `-D
  warnings`, the release build and `cargo deny`, plus 156 tests:
  - gimbald 15: F14's searched, unfree, hand-list-nested and refused
    attributes;
  - gm-core 81: Flatpak parsing on the recorded real outputs, every row of
    F8's mapping, `.flatpakref`, the catalog, the package list, F12's
    merging (hand list, automatic, and three "must stay separate" cases),
    ranking and folding;
  - gm-network 2;
  - gm-system 16: the stand-in `flatpak` for list, update, remove with and
    without data, a polkit refusal, a missing app, install, remote-info,
    and the catalog cache;
  - UI 42, of which 8 are new:
    - a Bazaar-installed Flatpak is listed, and an outside change shows
      without a click;
    - Remove, with and without deleting files;
    - Update and "Update all";
    - a `.flatpakref` opens the preview with its access and installs;
    - other remotes and a polkit refusal are said plainly;
    - search shows one row per app, installs NixOS first, and the open
      results follow;
    - choosing the Flatpak goes through its preview, and duplicates are
      noted;
    - "More from NixOS" installs.
- **[observed] Real data** (`p5b-logs/f12-coverage.txt`):
  - Flathub's catalog from Kyle's laptop (52 MB, 3,381 desktop apps) is
    read in 0.16 s.
  - The package list (24,568 packages) and the index build in 0.03 s, and
    a query takes about 2 ms (target: under 30).
  - F12: 54 apps match by the hand list and 758 automatically. I checked
    a spread-out sample of 40 automatic matches by hand and none was
    wrong.
- **[observed] gimbal-nix in the build VM** (`p5b-logs/nix-packages-build.txt`,
  `f14-eval.txt`):
  - The list builds: jq peaks at 2.9 GB for 4.5 s while building it, so it
    goes in the Gimbal cache through `gimbal-apps`.
  - The list in the system and in `gimbal-apps` is the same store path
    (`dv0a5i46…`).
  - A system with searched `localsend` and unfree `unrar` (flagged)
    evaluates.
  - These are refused: unfree without the flag, `steam` ("can't install as
    a package"), a nested attribute, and a missing one.
  - The index has all 55 Flathub entries and `needsSetup`.
- **[observed] The real app against real Flatpak and gimbald** in the build
  VM (`p5b-logs/screens/`, `recorded/`, `gimbald-job-*.log`):
  - **Setup.** The VM ran an installed-style config (VM-only, not
    committed): `gimbal-vm` plus `apps.json`, with Gimbal Manager and gimbald
    built from this tree. The app ran on Broadway as root, because the VM
    sat at its login screen and I don't type passwords into it. Root needs
    no polkit for Flatpak's system installation or for gimbald.
  - **Search "localsend":** one row, "NixOS · Flatpak", with Flathub's
    cached icon. The choice showed NixOS 1.18.0 recommended and the Flatpak
    1.19.0 verified, with "The Flatpak is newer".
  - **The Flatpak preview** came from Flathub: Tien Do Nam · Verified, open
    source, 23.4 MB, "Can read and change your Downloads folder" and "Can
    use the internet".
  - **Install:** the bar pulsed through the runtime stages, then "LocalSend
    is installed." with Open. `flatpak list` and the exported desktop file
    confirmed it.
  - **An outside downgrade** (`flatpak update --commit=…` in a terminal)
    showed 1.18.2 in the list without a click. "Check for updates" then
    offered 1.19.0, and Update brought it back.
  - **Moonlight's NixOS version** from the choice, and unrar (not open
    source) from "More from NixOS", both went through the real gimbald:
    `apps.json` recorded `"unfree": true, "pname": "unrar"`, and the rebuilt
    system has `bin/moonlight` and `bin/unrar`.
  - **Remove with "Also delete its settings and files"** removed LocalSend,
    its `~/.var/app` folder and the runtimes nothing used. Removing unrar
    through gimbald worked.
  - **Found and fixed:** an open search result stayed without "Installed"
    after its install, until the next search (`76c10d7`, with a test).
  - **A note on my test setup, not the product:** the first gimbald install
    reported success, but the system didn't change. My VM-only `#gimbal`
    config named `/etc/nixos/apps.json` by absolute path, which a pure flake
    evaluation can't read. Installed systems use a path inside the flake
    (`mkInstalledSystem`). With `./apps.json` it worked.

- **[observed] `nix flake check` on gimbal-nix `63aded4`** (from a git
  clone in the build VM, `p5b-logs/flake-check.log`,
  `home-snapshots-rerun.txt`):
  - the first run failed in `home-snapshots` subtest 8 (look ahead) with
    "btrfs send failed for 52 -> 53";
  - the same derivation, which is identical at stable `4b3ee91`, then
    passed;
  - the passing run also logged "btrfs send failed" for other pairs.

  So this is an intermittent fault in handoff 12's snapshot check, not
  P5b. Sometimes `btrfs send` fails on a just-made pair and that pair is
  skipped. It's left as a follow-up.
- **The build VM is back on its normal config** (`gimbal-vm` from
  `63aded4`, now with Flatpak and Flathub as installed systems have).
  Nothing from the checks is left installed.

## Not done

- **What polkit asks in a real desktop session (F7)** wasn't seen. The VM
  was at its login screen, and the checks ran as root. Flatpak's own rule
  (`org.freedesktop.Flatpak.rules`, seen in the VM) allows install and
  uninstall without a password for an active local session of a `wheel`
  user, so an admin account shouldn't be asked [inferred]. Over ssh, a
  non-root user was refused, and the app says "You didn't allow the
  change." This needs one look on the laptop after a release.
- **A `.flatpakref` downloaded from Flathub's website.** It's covered by
  tests with a real-shaped file, but not opened from a browser download.
- **The user installation** isn't used for installs (F7). User-installed
  apps are listed, updated and removed (covered by the stand-in tests); no
  real user install was made.
- **Browsing** (categories, one page per app with the kind chosen there),
  `.deb` and AppImage downloads in search, and Flatpak permissions editing
  are later (brief: out of scope).

## Follow-up (Dec 5): recipes in search

Kyle asked why Steam only showed as a Flatpak. Steam is on `needsSetup`:
NixOS's Steam setting does what the package alone can't. So gimbal-nix now
has a Steam recipe, and search offers recipes as an app's NixOS kind.

- **gimbal-nix `recipes/steam.nix`:** turns on `programs.steam`, with Remote
  Play and local game-transfer firewall openings. NixOS's Steam module turns
  on 32-bit graphics and the controller device rules.
  - Steam isn't open source, so recipes in `recipes/index.nix` may now list
    `unfree` names. Steam needs exactly `steam` and `steam-unwrapped`: with
    only `steam`, evaluation refused `steam-unwrapped`.
  - Recipes can also name their `flathub` id, and Steam's is
    `com.valvesoftware.Steam`.
- **gm-core `search`:**
  - a recipe whose Flathub app is in the catalog becomes that app's NixOS
    kind, "NixOS (set up by Gimbal) · Flatpak";
  - recipes without one (Docker, Tailscale) are their own entries;
  - an app with a recipe never gets the plain package as its NixOS kind.
- **gm-ui:**
  - the choice shows "NixOS, set up by Gimbal · Recommended" with what it
    changes;
  - a recipe-only app opens "Set up “Docker”?" with its changes;
  - both run the existing `InstallRecipe` (password, rebuild, Remove undoes
    it);
  - results and rows show "Installed" and "Also installed as …" for recipes
    too.
- **Checks:**
  - **[observed]** `check.sh` passes: 157 tests, including the new UI test
    "apps that need setup are offered through their recipe".
  - **[observed]** In the build VM, an installed-style system with the Steam
    recipe on evaluates, with `programs.steam.enable`, 32-bit graphics, and
    TCP ports 27036, 27037 and 27040 open. It builds, and `bin/steam` comes
    from NixOS's cache (`p5b-logs/steam-recipe-eval.txt`,
    `steam-recipe-build.txt`).
  - **[observed]** With the real catalog, package list and recipe index,
    "steam", "docker" and "tailscale" each find their recipe first
    (`p5b-logs/recipe-search-real.txt`).
  - **Not run:** Steam set up through the real gimbald, and Steam started on
    a real display.
