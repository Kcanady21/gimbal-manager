# P2: the gimbal-nix side of `.deb` import (Dec 3)

Built by Claude ("Yes, build P2"). Code: gimbal-nix fbad3ee (local, not pushed).
Scope: `../gimbal-manager-prompts/SCOPE-APPS.md` (A5–A7).

## What changed in gimbal-nix

- **`lib/deb-app.nix`** turns one `apps.json` entry into a package.
  - **Source:** the `.deb` by name and SHA-256, through a fixed-output reference that's never built while gimbald's GC-rooted copy is in the store.
    - **[observed]** `requireFile` labels its file unfree, and Gimbal OS doesn't set `allowUnfree`, so the builder makes its own reference. The user chose the file; nothing else is allowed by this.
  - **"patch" mode:**
    - autoPatchelf against a broad desktop library set (claude-desktop.nix's, plus common extras) and the `Depends:` map;
    - dlopen'd libraries listed as `runtimeDependencies`;
    - every program in `bin/` wrapped (GTK settings, xdg-utils on PATH);
    - desktop entries' `Exec`/`TryExec` pointed at the wrappers, and absolute `Icon` paths moved into `$out`.
  - **"fhs" mode:** the unpacked files go into a `buildFHSEnv` (appimageTools' library set plus the same libraries), with `/opt` bound in. Launchers run the `.deb`'s own paths inside it.
  - **Both modes:**
    - `chrome-sandbox` is dropped;
    - only `usr/` and `opt/` are taken;
    - maintainer scripts never run.
- **`lib/deb-depends.nix`:** Debian package names → nixpkgs packages, about 110 entries.
- **`apps.nix`** reads `appsFile` (when it exists), checks the schema and installs every entry.
- **`flake.nix`:**
  - `mkInstalledSystem` passes `appsFile = dirOf machine + "/apps.json"`; the VM and the USB stick pass `null`;
  - the desktop modules include gimbal-manager's `nixosModules.default` and `apps.nix`;
  - `services.gimbald.enable = !gimbal.live`.

**Push order matters.** The `gimbal-manager` input still points at v0.1.0, which has no `nixosModules`. gimbal-manager has to be tagged (v0.2.0) and the input bumped before gimbal-nix fbad3ee is pushed, or `stable` won't evaluate.

## Checks (build VM, nixpkgs 8ce6465)

**[observed] The real Claude Desktop `.deb`** (6.28899.6, 192 MB, the URL and hash from packages/claude-desktop.nix), built straight through `lib/deb-app.nix`:
- **patch mode:**
  - autoPatchelf satisfied everything, and `ldd` on the main binary has no "not found";
  - `bin/claude-desktop` is a wrapper of `lib/claude-desktop/claude-desktop`;
  - the three desktop actions point at it.
- **fhs mode:**
  - `bin/claude-desktop` runs `claude-desktop-env /usr/bin/claude-desktop`;
  - inside the environment, `/usr/lib/claude-desktop` is there and `ldd` has no "not found".

Two builder bugs found and fixed on the way:
- copying a desktop file onto itself;
- the desktop launcher removing a wrapper the `bin/` loop had just made.

**[observed] End to end:**
- **The setup:** a test machine folder shaped like an installed `/etc/nixos`, whose flake uses this gimbal-nix and the local gimbal-manager. gimbald ran in session-bus test mode with the **real** `nix-store` and a rebuild that builds (never switches) `nixosConfigurations.gimbal`.
- **`gm-apps install claude-desktop.deb <url>`:**
  - `apps.json` got the entry (publisher, summary, size, URL, Depends, mode patch);
  - the GC root points at the store copy;
  - the built system has `sw/bin/claude-desktop`, `com.anthropic.Claude.desktop` (Exec → the wrapper), `gimbald` and `gimbal-manager`;
  - 1 min 3 s, with no compatibility retry needed.
- **`gm-apps remove claude-desktop`:** `apps.json` empty, the GC root gone, and the rebuilt system has no `claude-desktop`.

## Not checked yet

- Launching an imported app on a real session (the build VM has no display); the laptop or the next ISO is where Claude Desktop actually opens.
- A real `nixos-rebuild switch` by gimbald on an installed system: the Apps tab (P3) and the laptop.
- A `.deb` that really needs FHS mode end to end; only the build was checked here, with Claude Desktop.
