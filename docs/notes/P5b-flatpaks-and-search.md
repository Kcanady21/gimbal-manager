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

(filled in below)
