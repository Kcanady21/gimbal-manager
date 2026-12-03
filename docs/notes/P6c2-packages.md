# P6c2: the fixed translator, Debian only (Dec 3)

Built by Claude ("Build P6c2 next"). Scope: `../gimbal-manager-prompts/SCOPE-APPS.md`, P6c2 and A13. Kyle, Dec 3: only Debian-based paths are translated, not Fedora.

## What's in it

**Debian only (A13).** Removed:
- the sandbox's Fedora 42 option, its fake `dnf`/`yum`/`rpm` and their files in `/etc`;
- `dnf`, `yum` and `zypper` handling in the translator;
- the Fedora-only names in the recipes (`moby-engine`, `docker-ce.repo`, `tailscale.repo`).

The only other Linux the sandbox offers is now Ubuntu 24.04. A script that tries `dnf` is still recorded, and stays "can't set up yet".

**gimbal-nix:**
- **`lib/deb-programs.nix` (new):** 110 Debian names that install programs, mapped to nixpkgs. Examples: `git`, `jq`, `build-essential` (gcc, make, binutils), `nodejs`/`npm`, `golang-go`, `default-jre` (jdk21), `ffmpeg`, `ripgrep`, `fd-find`, `net-tools`, `openssh-client`.
  - Free software only.
  - Every name was checked against nixpkgs 8ce6465.
- **`lib/deb-depends.nix`** supplies the library names, which go to nix-ld.
  - **Added:** `libfuse3-4`.
  - **Not added:** `libfuse2`, because FUSE 2 is gone from nixpkgs as end-of-life. Also not `libfuse3-3`: nixpkgs' FUSE 3.18 provides `libfuse3.so.4`, so it would be the wrong library. The build VM caught this.
- **`apps.nix`:**
  - reads `apps.json`'s new `translated` list (`{ id, name, insteadOf, debs }`, schema 1);
  - installs the programs system-wide and adds the libraries to `programs.nix-ld.libraries`;
  - asserts that every name is in one of the two maps;
  - adds `debPackages` to the index: 217 names, each with its kind (`program`, `library` or `base`) and the nixpkgs packages with versions.

**Gimbal Manager:**
- **gm-core:**
  - `nixindex::DebPackage`;
  - `apps::TranslatedApp` (`upsert_translated` merges, `remove_translated`);
  - `translate`'s new `Verdict::Packages { recipes, debs }`. A line is translated only when every package on it is base, a recipe's, or a known name. One unknown package, or a local `./x.deb`, leaves the whole line for later.
- **gimbald `InstallTranslated(id, name, instead_of, debs)`:**
  - ids must be `command-<name>`, so they can never be a `.deb`'s or an attribute's;
  - only index names are accepted, and base names are dropped;
  - each name is logged with what it becomes;
  - it rebuilds, and puts `apps.json` back on failure. `Remove(id)` handles these too.
- **The review's "Changes to the system"** gains a **Packages from Gimbal OS** row with a checkbox, for example "git → git-2.56.1 · for prebuilt programs: libfuse3-4". The "lines these replace" list includes those lines.
- **Install order:** recipes, then the packages, then the home-folder files, each step only if the one before worked.
- **The list** shows "Packages for demo" with Remove.
- **The drivers:** `gm-apps install-translated ID NAME DEB...`, and `gm-sandbox` prints each recorded line's verdict.

## Checks

- **[observed]** `scripts/check.sh` passes with 76 tests:
  - gm-core 38: apt lines with all-known, mixed-with-a-recipe, one-unknown and local-`.deb` packages, and `dnf` not translated;
  - gimbald 10: only known names, base names dropped, a bad id refused, Remove;
  - UI 23: recipe, then packages, then files, then Remove.
- **[observed] Build VM, end to end.** The setup: an installed-style config, gimbald in test mode, the real Nix, building but never switching.
  - The index has 217 Debian names (110 programs, 106 libraries, 1 base).
  - **`install-translated command-demo demo git ripgrep libfuse3-3 libc6`**, with the earlier map (10.8 s): `git` and `rg` appeared in the built system and `libc6` was dropped as base. Remove took them out again.
  - **An unknown name** was refused by gimbald, and the rebuild refuses one too (`libfuse2`).
  - **A direct build with `libfuse3-3`** found that nix-ld got `libfuse3.so.4`, which is why `libfuse3-3` was then dropped from the map.
- **[observed] Real installers in the VM sandbox, shown Ubuntu, then translated:**
  - **Docker:** 3 lines not needed, 5 covered by the Docker recipe, none left over.
  - **Tailscale:** 2 not needed, 3 covered by its recipe, none left over.
  - **NodeSource `setup_22.x`:** both recorded lines not needed. That script only adds NodeSource's apt repository and leaves the `apt-get install nodejs` to you.
- The VM's test folders were deleted afterwards.

## Not done

- **Library versions:** library names map by package, not by library version. P6c4's test set should check each library entry's file names.
- **Moved to P6c3** (noted in the scope): the nixpkgs lookup and your own recipes, since only the model uses them.
- **A real switch and the password prompt** wait for the laptop.
