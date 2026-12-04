# P3: the Apps tab, the NixOS-version choice and `.deb` opening (Dec 3)

Built by Claude ("Yes, build P3"). Scope: `../gimbal-manager-prompts/SCOPE-APPS.md`:
- P3, P4;
- A10, with the choice screen's wording as Kyle asked: a short comparison, and the `.deb`'s update sentence depending on whether Gimbal Manager can check the vendor.

## What's in it

**The Apps tab** (`crates/gm-ui/src/apps_page.rs`), beside Settings:
- **Installed by you:** the imported `.deb`s and the NixOS versions, each row with Remove.
- **Install a .deb…:** a file chooser.
- **The preview** (an `AdwAlertDialog`, wide layout):
  - app, `.deb` size, and version and publisher when there's no NixOS match;
  - the trust note ("doesn't come from Gimbal OS… your account's access…");
  - a note naming the setup scripts, which never run;
  - the problem, for an arm64 or broken package.
- **The choice (A10):** when gimbal-nix's index has the package:
  - **"NixOS version — X · Recommended"** (selected by default) and **"This .deb — Y, from Vendor"**, with the agreed descriptions;
  - the `.deb`'s update sentence is the "can't check" one until P5;
  - one comparison line: "The .deb is newer." / "The NixOS version is as new or newer." / "Can't compare the versions.";
  - a `.deb` that can't be installed (for example arm64) can still take the NixOS version.
- **Progress:** a dialog with a bar, the stage, and the build log under **Details**. Details opens by itself on a failure.
- **Opening a `.deb`:** the app handles `application/vnd.debian.binary-package`.
  - Double-clicking one, or running `gimbal-manager FILE`, opens the Apps tab and its preview.
  - **[observed]** A dialog presented before its window mapped never showed on a cold start. Dialogs now wait for the window to map.

**Elsewhere:**
- **gimbald:**
  - `InstallNixpkgs(s attr, s instead_of)` accepts only attributes in the index (`GIMBALD_NIX_INDEX` in tests);
  - `Remove` takes either kind.
- **gm-core:**
  - `apps.json` gains a `nixpkgs` list (schema 1, additive);
  - `nixindex` (the index, version comparison, the comparison line);
  - `deb::maintainer_scripts`.
- **gm-system:** `inspect_deb` (`dpkg-deb --field` / `--info`, unprivileged) and `install_nixpkgs`. The Nix package puts `dpkg` on Gimbal Manager's PATH.
- **gimbal-nix** (3dcab7d, 71d4969):
  - **`lib/deb-nixpkgs.nix`:** 51 vendor `.deb` names → nixpkgs attribute, app name and, where it differs, `pname`.
    - Apps that need their NixOS module (Steam, TeamViewer, VirtualBox and others) are left out.
  - **`apps.nix`:**
    - builds `share/gimbal/nixpkgs-apps.json` from Gimbal's own nixpkgs (version, description, unfree), with `pathsToLink` `/share/gimbal`;
    - installs `apps.json`'s `nixpkgs` list (an assertion refuses unknown attributes);
    - `allowUnfreePredicate` allows only the chosen apps' names;
    - Gimbal Manager is the default app for `.deb` files.

## Checks

**[observed]** `scripts/check.sh` passes, with 47 tests:
- gm-core 23, gm-network 2, gm-system 1;
- gimbald 8, adding the NixOS path and the preview;
- UI 13, adding six Apps-tab tests:
  - the preview with the trust and setup-script notes, then installing;
  - the NixOS choice: default, comparison line, installs the NixOS app, and choosing the `.deb` instead;
  - an arm64 `.deb` that can still take the NixOS version;
  - a failed install opening Details;
  - Remove;
  - the two tabs.

**[observed] Broadway, against the fakes:** the choice screen for a test `code` `.deb` shows:
- both choices with their descriptions;
- "The .deb is newer.";
- the trust note and the setup-script note.

The first version was too narrow, so the comparison and notes scrolled out of sight. It's now wide, and repeated details are dropped when there's a NixOS match. Install then showed the progress dialog, and the list showed the app with Remove.

**[observed] End to end in the build VM.** The setup: an installed-style config folder using this gimbal-nix and gimbal-manager; gimbald in session test mode; the real nix-store; a build-only rebuild.
- **With no apps:**
  - the system has the index (51 apps; `code` → vscode 1.147.0, unfree);
  - `mimeapps.list` has `application/vnd.debian.binary-package=io.github.kcanady21.GimbalManager.desktop`;
  - the gimbal-manager wrapper has dpkg on its PATH.
  - This run first found a real bug: with nothing chosen, `allowUnfreePredicate` was undefined and home-manager failed to evaluate. It's now always defined (allows nothing until chosen).
- **`install-nixpkgs vscode code`:** installed VS Code 1.147.0 from NixOS in 38 s. The built system has `code`, so unfree was allowed by name.
- **The Claude Desktop `.deb`** installed beside it (patch mode).
- **`install-nixpkgs hello`:** refused ("isn't one of the NixOS apps Gimbal offers").
- **`remove vscode`:** `code` is gone and `claude-desktop` stays.

## Not done

- **The polkit password prompt and a real `nixos-rebuild switch`** happen only on a real install: the laptop or the next ISO.
- **The see-through look** can't be shown by Broadway.
- **P5** (update checks), so every `.deb` gets the "can't check this vendor" sentence for now.
- **Updating a nixpkgs app** happens with `gimbal update`, as for the rest of the system.

## Dec 4: the dialog closes when a change works

Kyle, from the laptop: the progress dialog stayed open after a good `.deb`
install. Now (`run_then` in `apps_page.rs`):

- **A change that worked closes its dialog** and says so in plain words: the
  note above the list and a toast on the Apps tab ("Brave Origin is
  installed. Find it in your apps.", "Visual Studio Code is installed.",
  "Docker is set up."). When the window isn't the one in front (a rebuild
  takes minutes), a desktop notification says the same (`gio::Notification`;
  never from the tests' stand-in).
- **A failure keeps the dialog open** with the error and Details opened, as
  before, and no toast.
- **A chain** (a sandbox run's recipes → packages → files) closes each step's
  dialog as it works and says it once, at the end ("Installed demo in your
  home folder.", or the last step's sentence when there are no files).
- The dialog's response handler now clears `page.progress` only when the slot
  still holds that dialog: in a chain the next step's dialog is already there
  when the previous one finishes closing.
- Tests: `finish()` waits for `last_outcome` and checks the dialog closed
  (success) or still open with Close (failure); toasts checked for a `.deb`,
  the NixOS version, a recipe-only run, and the end of a chain.
- **The name it says is the launcher's**: a `.deb`'s summary is often a
  sentence (Brave Origin's is "The web browser from Brave"), so the toast
  takes the first `Name=` of the `.deb`'s desktop files
  (`gm_system::deb_app_name`, `gm_core::deb::desktop_name`), else the
  summary. Unpacking the data archive takes about 3 s for Brave's 140 MB
  `.deb` (build VM), so it runs beside the install job, not in the preview.
