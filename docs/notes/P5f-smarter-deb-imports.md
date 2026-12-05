# P5f: smarter `.deb` imports

Built by Claude, Dec 5, 2026. Kyle's answer to the brief: "I'd rather have
the NixOS version first then use the recipe. Otherwise everything else
sounds good". Brief: `../gimbal-manager-prompts/P5f-smarter-deb-imports.md`
(F1–F6). Evidence is in `../gimbal-nix-prompts/p5f-logs/`. Released as
v0.8.0 (`3d17ac5`, Kyle: "Release 0.8.0") with gimbal-nix's recipes (F6):
gimbal-nix main = stable = `357bc5a`; the package cache was refreshed
(`publish-cache-357bc5a.log`).

## What changed for the user

- **A `.deb` that only adds an apt source (F1)**, like Proton VPN's
  `protonvpn-stable-release`:
  - the preview says "This file doesn't contain an app: it only adds Proton
    Technologies AG's download source to Ubuntu, which Gimbal OS doesn't
    use.";
  - nothing from the file itself can be installed;
  - when Gimbal knows the app behind it, that's offered ("Set up “Proton
    VPN” instead?"); otherwise **Search the Store**, with the name filled
    in from the package's summary ("Example VPN stable release" →
    "Example VPN").
- **Recipes in the `.deb` preview (F2):** a recipe that provides the
  package is offered like a NixOS version, with its changes ("It will:
  install the Mullvad VPN app; run its background service
  (mullvad-daemon); …").
  - **The order is Kyle's:** the NixOS version first, then the recipe,
    then the `.deb`; the first is chosen. With only a recipe, it's chosen
    and marked Recommended.
  - **The `.deb` stays a choice,** saying what it will lack ("Without the
    setup, Mullvad VPN can't connect: it needs its background service…").
  - The button says **Set up** for a recipe, **Install** otherwise.
- **Three new recipes (F3):** Mullvad VPN (`services.mullvad-vpn` with its
  app), TeamViewer (`services.teamviewer`, unfree) and Proton VPN
  (`proton-vpn` from nixpkgs). Steam's recipe gained its `.deb` note.
- **Try compatibility mode (F4):** an imported `.deb`'s app page says
  "Doesn't open?" with **Try compatibility mode**. In compatibility mode
  it says why (you chose it, or the normal build failed) and offers **Back
  to normal mode**. A mode you chose stays through updates.

## How it's built

- **gimbal-nix:**
  - `recipes/mullvad-vpn.nix`, `recipes/teamviewer.nix` and
    `recipes/proton-vpn.nix`, plus their `index.nix` entries;
  - `debNote` in `index.nix` (it reaches the index as is);
  - `proton-vpn` added to `needsSetup`, so search offers the recipe, not
    a plain package.
- **gm-core:**
  - `deb::content_paths` (the `dpkg-deb --contents` listing) and
    `deb::only_apt_source`: every file is apt plumbing (under `etc/apt/`,
    `usr/share/keyrings/` or `usr/share/doc/`, or a `.sources`, `.list`,
    `.gpg` or `.asc` file), with at least one source file. Proton's
    `.deb` also keeps a copy of its sources file under
    `usr/share/protonvpn-stable-release/`, hence the suffixes;
  - `Index::recipe_for_deb` and `Recipe.deb_note`;
  - `DebApp.mode_chosen` (`modeChosen`, written only when true).
- **gm-system:** `Preview.files`; `Client::set_deb_mode`; the `gm-apps`
  example's `set-deb-mode ID fhs|patch`.
- **gimbald:**
  - `SetDebMode(s id, s mode)`, under the manage-apps polkit action. It
    changes only the mode, rebuilds, and puts `apps.json` back on failure.
    Compatibility mode sets `modeChosen`; normal mode clears it;
  - `InstallDeb` goes straight to a chosen mode (no patch attempt first)
    and says "…, in compatibility mode, as you chose."
- **gm-ui:** the preview (`apps_page.rs` `show_preview`: the three-way
  choice, the apt-source message, Search the Store); the app page's mode
  row (`app_page.rs` `mode_row`); `Job::SetDebMode`.

## Checks

- **[observed] `scripts/check.sh` passes** (`check.log`): gm-core 111 (2
  new), gm-system 26, gimbald 29 (2 new), UI 67 (5 new), the release build
  and `cargo deny`.
- **New tests:**
  - **gm-core:** Proton's and Minecraft Launcher's real file lists (saved
    from the build VM into `testdata/deb/`), and the recipe lookup;
  - **gimbald:** compatibility mode by hand, kept through an update (one
    rebuild, no patch attempt) and back; a mode that doesn't build is put
    back; unknown ids and modes are refused;
  - **UI:** an apt-source `.deb` with a recipe (Set up works) and without
    (Search the Store); a recipe `.deb` (recipe first, the `.deb`'s note,
    the `.deb` still installable); the NixOS → recipe → `.deb` order; Try
    compatibility mode and Back, and one that fails.
- **[observed] Proton VPN's firewall need** (`proton-reverse-path.log`):
  - in Gimbal's nixpkgs the firewall's reverse-path check defaults to
    "loose";
  - a NetworkManager WireGuard tunnel that routes everything (the kind
    Proton's app makes), to a test peer in a network namespace, passed
    traffic (handshake, ping);
  - so the recipe sets nothing beyond the app.
- **[observed] The build VM, real vendor files** (installed-style config,
  VM-only; `deploy-installed-style*.log`, `screens/`):
  - **Proton VPN's `.deb`:** the preview caught it and offered the recipe
    (3). Set up through the real gimbald installed `protonvpn-app` (job 37,
    "Set up Proton VPN.");
  - **Mullvad VPN's `.deb`:** the recipe first with the `.deb`'s note (4).
    After Set up, `mullvad-daemon` was active;
  - **TeamViewer's `.deb`:** the same (5); `teamviewerd` was active;
  - **They start** (`recipe-apps-start.txt`, `shot-*.png`, checked by
    eye):
    - **Mullvad VPN:** its login screen, so the app reaches its service
      (from the `.deb` alone it couldn't);
    - **TeamViewer:** its licence agreement;
    - **Proton VPN:** it asks to create a desktop keyring for its sign-in,
      which the bare test session doesn't have. With a session keyring
      that's its first step; its main window is a laptop check;
  - **Webex, compatibility mode** (`webex-compat-mode*.log`):
    - imported in patch mode; Try compatibility mode rebuilt it as an FHS
      build (a different store path) in 24 s;
    - the same `.deb` installed again said "…, in compatibility mode, as
      you chose." and kept it;
    - Back to normal mode returned to patch mode with `modeChosen` gone;
    - in each mode Webex started as far as the desktop keyring's unlock
      prompt (the test session again).
  - **Found and fixed on the way:**
    - the recipe line lowercased whole sentences ("install the proton vpn
      app", screen 1); only each change's first letter is lowered now;
    - recipes are refused for root by design (screen 2), so the VM check
      ran as kyle. The staged VM config had a VM-only polkit rule letting
      kyle call gimbald without a prompt, because SSH has no polkit agent.
      It was never in a commit.
  - **The build VM is back** on its normal config (`deploy-restore.log`),
    with Gimbal Manager 0.7.0. The new recipes in gimbal-nix's working
    tree are harmless there (`gimbal-vm` ignores `apps.json`).
- **Not run in the VM:** the app page's mode buttons themselves, because
  GTK 4.24's Broadway still crashes on app pages (P5c). The same gimbald
  call ran through `gm-apps`, and headless tests cover the buttons.

## Not done, or different from the brief

- **Dropbox** needed nothing: its NixOS version is already offered.
- **"An update keeping the chosen mode"** is tested in gimbald (where it
  happens) and in the VM, not in the UI (the UI's stand-in doesn't model
  updates).
- **Warp on a real display** stays a laptop check (the report's item 5).

## Real hardware (Kyle, on the laptop)

1. Open Proton VPN's or Mullvad's `.deb` from Downloads: the preview offers
   the Gimbal setup; set it up and sign in.
2. Warp: import it and check it opens.
3. An imported app that doesn't open: Try compatibility mode.
