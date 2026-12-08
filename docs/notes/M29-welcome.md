# M29: Welcome, tour, starter apps and What's new

Built by Claude, Dec 8, 2026 (Kyle: "Build M29 as written"; WL-e wasn't
answered, so "A few choices" is History and AI as written). The brief is
`../gimbal-manager-prompts/M29-welcome.md`. Logs and screenshots are in
`../gimbal-nix-prompts/m29-logs/`.

Version: Gimbal Manager 0.38.0, released Dec 8 (below).

**Kyle, mid-build:** "Sorry, you don't actually need to do any of the
screenshot stuff. I want to have a proper background before that." So the
tour ships **without pictures** for now. Each card has its words and its
Show me button. `scripts/welcome-screens.sh` retakes the pictures in the
build VM once the background is in; each card then gets `Some(include_bytes!(…))`
(see `cards()` in `welcome.rs`).

## What was built

- **The welcome** (`gm-ui/src/welcome.rs`), its own window from Gimbal
  Manager:
  - **When it opens (WL1, CachyOS-style):** at every login while "Show at
    every login" is on. The switch is at the bottom of every page and is
    saved at once.
  - **Where that's kept:** `~/.config/gimbal/welcome.json`
    (`show_at_login`, `walked`, `seen_release`; a missing file means on).
  - **The first time:** a walk-through of Welcome, Internet (the Wi-Fi
    list when offline), Coming from another computer? (Restore…), A few
    choices (History and AI), Apps, Tour and Done, each with Back, Next and
    Skip.
  - **After that:** a home page with Install apps, Take the tour, What's
    new (marked **New** after an update), Bring files from another
    computer, A few choices and Settings.
  - **Stepping aside:** while Gimbal Manager's own window does what the
    welcome sent it to (a restore, Settings, Show me), the welcome hides,
    and comes back after.
  - **Closing:** when nothing is installing and Gimbal Manager's window
    isn't shown, the app quits.
- **Starter apps** (`gm-core/src/starter_apps.rs`): 57 apps in 9 groups,
  each with one source by D13 (recipe, NixOS, `.deb`, AppImage, Flathub,
  install command):
  - 8 recipes and 44 NixOS packages;
  - Claude (`.deb` from Anthropic's apt repository) and ArtCraft Launcher
    (`.deb` from its GitHub release);
  - Kdenlive (Flathub: NixOS has it only as `kdePackages.kdenlive`, which
    gimbald doesn't install);
  - Hermes Agent (its install command);
  - Sunshine (Settings → Sharing's remote desktop).

  The page has a search box, "Installed" ticked and greyed, and works
  offline (greyed, with a link to Internet). Icons come from Flathub's
  cached catalog, else the group's symbolic icon.
- **Installing them together (WL5):**
  - **One gimbald call:** `.deb`s are downloaded and checked as an update
    would be, then everything that changes the system goes to gimbald's new
    **`InstallMany`**: one rebuild and one History record.
  - **Then the rest:** the Sunshine setting (and Sunshine started, as
    Settings → Sharing does), Flatpaks, and install commands last, in
    Gimbal Manager's sandbox run.
  - **Progress:** the Done page shows each app's state and the line "7
    apps installed" or "6 apps installed, Zoom didn't". It ends with one
    notification.
- **gimbald `InstallMany(a(ss), a(hsss))`** (`many.rs`):
  - each item gets its single install's checks; `prepare_deb`,
    `prepare_appimage` and `nix_app` are now shared with
    `InstallDeb`/`InstallAppImage`/`InstallNixpkgs`;
  - one rebuild;
  - on failure everything goes back, then the items are tried one at a
    time, `.deb`s in compatibility mode too, so the one that broke it is
    named and the rest go in.
- **What's new (WL7):**
  - Settings → About gets a What's new button beside the Gimbal OS version
    and **Welcome & tour…**;
  - the changelog dialog shows the newest release open and older ones
    folded;
  - `gm-core/src/welcome.rs` parses the changelog.
- **The tour (WL6):** six cards. Their words use the person's own
  shortcuts (M6b's files: the launcher's keys, Super+/), and **Show me**
  opens the real thing: the Control Center, the launcher, Settings →
  Windows, Gimbal Manager, Gimbal Files, and History.
- **`--welcome`**, **`--welcome-at-login`** (quits at once when the switch
  is off) and **`--store`** (the Store tab).
- **gimbal-nix:**
  - `desktop/welcome.nix`: the `gimbal-welcome` user service (not on the
    USB; `KillMode=process`) and `/etc/gimbal/CHANGELOG.md`;
  - `CHANGELOG.md`, backfilled to Dec 2;
  - recipes `lact` (`services.lact`) and `syncthing` (runs as the person,
    its ports on home networks only through the new
    `gimbal.firewall.homePorts`);
  - `lact` added to `needsSetup`;
  - a Mango `window_rule` so the welcome floats centred, 760×800.

## Different from the brief, or found while building

- **Tour pictures:** none for now (Kyle, above).
- **Existing people see it too.** That's CachyOS-style, as Kyle asked; WL1's
  `welcome-since` idea is gone.
- **The Library** lists the apps once they're in; the live states are on
  the welcome's Done page.
- **Found in the build VM and fixed:**
  - **Search:** after one search, groups never came back. GTK 4's
    `is_visible()` also checks the parent; the filter now uses the row's
    own `get_visible()`.
  - **Width:** the list narrowed when a search left short rows; the page
    width is steady now.
  - **A crash** when the list was refreshed with an app newly installed: a
    borrow held while ticking its box (test
    `apps_already_installed_show_ticked_without_a_crash`).
  - **Gimbal Manager stayed running unseen** after the login's welcome
    closed; it quits now.
  - **Sunshine** wasn't started after its setting; it is now.
  - **The welcome covered Gimbal Manager's restore dialog;** it steps aside
    now.
  - **The window** was tiled full screen; Mango's rule floats it.

## Checks

- **`scripts/check.sh`** passes (`m29-logs/check.log`):
  - gimbald 58, with 2 new: one rebuild for three kinds, and the item that
    broke it is found;
  - gm-core 343, 12 new;
  - UI 174, 10 new: the walk-through with installs, a failed app, offline,
    search, the switch and home, the tour's keys and Show me, About's What's
    new, Sunshine, already-installed apps, and AI off.
- **Sources** (`m29-logs/sources.txt`, `check-sources.sh`): all 53 NixOS
  attributes, recipes and Flathub ids resolve, and so do Claude's apt
  repository, ArtCraft's release asset and Hermes's install script.
- **Build VM**, an existing install updated in place (`vm-*.log`):
  - **At login:** the welcome opened by itself, centred.
  - **History:** turned on from the welcome (gimbald job; `history-on`).
  - **One rebuild:** LACT, Syncthing, KeePassXC and Claude Desktop (its
    `.deb` downloaded from Anthropic's apt repository) in **one** gimbald
    job (151): "Installed 4 apps: …".
  - **Sunshine:** remote desktop on in job 152, and later Sunshine
    started from the welcome.
  - **Checks after the install:**
    - `lactd` active;
    - Syncthing running as kyle, its page on 127.0.0.1:8384 only;
    - Syncthing's 22000/tcp and 21027, 22000/udp in the home zone only;
    - no failed units.
  - **Closing:** closing the welcome mid-install, the installs finished.
  - **The next login** opened on home, with What's new marked New. Opening
    What's new cleared the mark.
  - **The switch off:** the next login had no welcome.
  - **Restore…** opened Gimbal Manager's restore with the welcome out of
    the way, and the welcome came back after.
  - **Afterwards:** the VM went back to the release (`20817bf`, system
    `1crvhgc2…`) and was powered off.

**Not seen:** the Wi-Fi page offline (the VM is wired; tests cover it), a
Flatpak or an install command through the welcome in the VM (Kdenlive and
Hermes; tests cover the plan), a real fresh install, and the tour's
pictures.


## Released

Dec 8 as v0.38.0 (Kyle: "Release 0.38.0"):
- tag `v0.38.0` at `f9cebe4`, main pushed;
- gimbal-nix main=stable=`60974c3` (with `2988dc4`), relocked
  (`m29-logs/relock.log`);
- `deploy-release.log`: `jqvdwha0…-gimbal-manager-0.38.0`, no failed units,
  the changelog, the welcome service and Mango's rule in place. That build
  is the committed code; the last VM-tested build was the same code before
  `cargo fmt` and two clippy fixes;
- `publish-cache-60974c3.log`: signed (`gimbal-cache-1`);
- the VM powered off.

CHANGELOG.md's 0.38.0 section has no "Gimbal OS <commit>." line: a commit
can't name itself. The next release adds `60974c3` there.
