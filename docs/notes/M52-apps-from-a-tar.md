# M52: install apps from a tar file

Built Dec 22, 2026 across `gimbal-manager`, `gimbal-nix`, and `gimbal-files`.
Committed locally; Kyle pushes. Releasing needs all three repos together.

## What changed

### `gimbal-nix`
- **`lib/prebuilt-app.nix`** (T5): extracted the shared builder from
  `lib/deb-app.nix` (patching, dlopen RUNPATH, requiredLibs check, FHS
  fallback, wrappers, desktop entry rewriting, room wrapper). Verified that
  an existing `.deb` app's `.drv` path is identical before and after:
  - patch: `/nix/store/36jfz8sxw4wz29r7v24g3p0dgxg52wh0-demo-1.0.drv`
  - fhs: `/nix/store/8riszdkdhjiw4mgmpbddfgra3s2gr06r-demo-1.0.drv`
- **`lib/tar-app.nix`**: unpacks the stored tar archive inside the Nix build
  sandbox (never as root in `gimbald`), drops `chrome-sandbox`, unwraps a
  single top folder, checks that `app.program` exists, installs under
  `$out/opt/<id>/`, extracts ASAR icons via a bounded Python reader when
  `menu.iconAsar` is set, rewrites or generates the `.desktop` entry named
  after `menu.desktopName`, and hands off to `lib/prebuilt-app.nix`.
- **`lib/tar-nixpkgs.nix`** (T1): maps `antigravity` / `antigravity-app` →
  `antigravity-hub`, `jetbrains-toolbox` / `jetbrains toolbox` →
  `jetbrains-toolbox`, `syncthing` → recipe `syncthing`, `zen` / `zen browser`
  → built-in `zen`.
- **`apps.nix`**, **`flake.nix`**, **`checks/trial-app.nix`**,
  **`checks/apps-eval.nix`**: read `apps.tars`, assert no id clashes against
  debs/appimages/flakes, expose `tars` in `share/gimbal/nixpkgs-apps.json`,
  accept tar hand-list attrs in `knownByAttr`, and add `kind = "tar"` to
  `lib.trialApp`. Double-click MIME defaults are unchanged.

### `gimbal-manager`
- Pure-Rust tar crates matching Gimbal Files (`tar`, `flate2`, `lzma-rust2`,
  `bzip2`, `ruzstd`); added `bzip2-1.0.6` to `deny.toml` (already allowed in
  Gimbal Files on Nov 29, 2026). `cargo deny check` passes.
- **`gm-core/src/tarapp.rs`**: magic-byte format detection for all five tar
  formats, 4 GiB / 10 GiB / 200,000-entry / 16 MiB limits, path/link/device
  refusal, macOS `._*`/`__MACOSX` skipping, single top-dir unwrap, bounded
  Electron ASAR header/index reader, T2 refusal sentences, program scoring
  (including Vulkan layer ambiguity for `lsfg-vk`), identity resolution
  (`.desktop` → `package.json` → `application.ini` → file name, never
  Electron's `version` file), icon selection (including ASAR `icon.png`),
  command-only detection, updater detection, and `match_keys`.
- **`gm-system/src/tarapp.rs`**: single-pass streaming reader with
  cancellation support; streams ASAR headers and `package.json` without
  unpacking or running anything.
- **`apps.json` schema 1 (additive)**: `TarApp` and `TarMenu` under `tars`;
  clash checks across every app kind; wired into `generations`, `export`,
  `restore`, `nixindex`, `page`, `search`, `auto_update`, `screen`, `terminal`.
- **`gimbald`**: `InstallTar(h fd, s url, s fields)` validates every field
  strictly, never opens the tar, copies/hashes/stores it, sets GC root,
  builds patch-first with FHS fallback, restores everything on failure;
  `Remove`, `restore`, `pinned`, and `update` updated; `nix_app` accepts
  `tars` hand-list attrs.
- **`gm-ui/src/tar_ui.rs`**: "Reading the file…" with Cancel, preview with
  Gimbal/recipe/NixOS choice first (both versions shown), editable name,
  program picker when unsure, command-only menu switch, Vulkan/updater notes,
  screener label and connections, **Install** / **Cancel** (no "Run once").
- **"Install a tar file…"** button beside "Install an AppImage…" in
  `apps_page.rs`; `open_file` and `gimbal install` route tar files before
  falling back to `.deb`.
- Rooms: test verifies `antigravity` matches `RUNS_COMMANDS` (default `Off`).

### `gimbal-files`
- `fileops/menu.rs`: **Install with Gimbal Manager…** for a single tar-type
  file (by name only, not in portal or Trash), through
  `app.install-with-manager`.
- `app.rs`: passes `PATH` directly (no `--install-folder`) when the path is a
  file rather than a directory.

## Real-file verification (`~/Downloads`, read-only)

| File | Result |
|---|---|
| `Antigravity.tar.gz` | Antigravity 2.42.0, `antigravity-app`, `antigravity-app.desktop`, `resources/app.asar` → `icon.png`, updater note, `antigravity` match key |
| `jetbrains-toolbox-3.9.0.88839.tar.gz` | `bin/jetbrains-toolbox`, `bin/toolbox.svg`, `jetbrains-toolbox` match key |
| `syncthing-linux-amd64-v2.1.6.tar.gz` | `syncthing`, `syncthing` match key (recipe offered) |
| `zen.linux-x86_64.tar.xz` | `zen`, `zen` match key (Gimbal's own Zen offered) |
| `spotifast-v0.17.2-x86_64-unknown-linux-gnu.tar.gz` | `spotifast` |
| `Bibata-Modern-Ice.tar.xz` | refused: "This is a cursor theme, not an app." |
| `lsfg-vk-2.0.0.r16.g21fbd1b.tar.xz` | `ask_program = true`, Vulkan layer note |

## Build verification

- `lib.trialApp` built real `Antigravity.tar.gz` in patch mode:
  `/nix/store/1y3lnsimm4xb8h9mby2knrwvldfwcfgn-antigravity-2.42.0`
  - `share/applications/antigravity-app.desktop` (`Name=Antigravity`,
    `Exec=antigravity-app %U`, `Icon=antigravity`)
  - `share/icons/hicolor/512x512/apps/antigravity.png` (512×512 RGBA PNG)
  - `bin/antigravity-app` wrapped through `gimbal-room run antigravity`
  - `chrome-sandbox` dropped
- `nix build .#checks.x86_64-linux.trial-app`: passed all 4 kinds (`.deb`
  patch, `.deb` fhs, AppImage, tar).
- Built binary was not run on Kyle's desktop.

## Not tested here

- Running Antigravity's trial window on a private headless Mango (needs
  `GIMBAL_TRIAL_FLAKE` / VM session) and interactive install in the build VM.
- Full `gm-ui` UI test suite (three parts) on a private display.
- `the_view_shows_ubuntu_and_the_stand_ins` (needs `GIMBAL_DBUS_PROXY` set to
  the installed Gimbal Manager's `xdg-dbus-proxy`).

## Releasing

Release `gimbal-manager`, `gimbal-files`, and `gimbal-nix` together.
