# M52: install apps from a tar file

Built Dec 22, 2026 across `gimbal-manager`, `gimbal-nix`, and `gimbal-files`.
r1 review fixes (F1–F11 from `M52-r1-fixes.md`) completed Dec 22, 2026.
r2 fixes (G1–G10 from `M52-r2-fixes.md`) built by Claude (Opus 5.6) the same day:
see **r2** below; where the two differ, r2 is right.

**Released Dec 22, 2026 as 0.74.0** (Kyle: "Release M52"): tag `2226e59`,
Gimbal Files 0.5.0 (tag `ed594ff`), gimbal-nix main = stable = `4e729bb`,
cache `26c09a8`. On the release commits: 1,464 tests passed here, 1,488 in
Gimbal Files (its first run had one save-dialog timeout under load; the full
check then passed on its own). Kyle's whole system was built before `stable`
moved.

## What changed (M52 + r1 fixes)

### `gimbal-nix`
- **`lib/prebuilt-app.nix`** (T5, unchanged since `b208617` extraction): shared
  builder from `lib/deb-app.nix`. `.deb` `.drv` paths verified **identical**
  between `b20861724a14019f93997d92bdffc5bd3398ffc2` and the current tree:
  - patch: `/nix/store/1yjj2izj07k5qkfrfgbig4nqxslwifpq-demo-1.0.drv` (`patch_eq=1`)
  - fhs: `/nix/store/zsfapjfwrws6s74cvx1i2haakwa8ymdp-demo-1.0.drv` (`fhs_eq=1`)
- **`lib/tar-app.nix`**, **`lib/tar-desktop.py`**, **`lib/tar-asar-icon.py`**
  (F2–F5):
  - Extracted Python helpers out of nested heredocs so shipped `.desktop`
    files and ASAR icons always build cleanly in both patch and FHS modes.
  - Passed every untrusted `apps.json` value through `lib.escapeShellArg` with
    `--` guards; wrote generated `.desktop` files as pure Nix data via
    `pkgs.writeText` with desktop string escaping (`\r`/`\n`/`\t` stripped,
    `\` escaped).
  - Pointed `Exec=` in both shipped and generated `.desktop` entries at the
    bare safe launcher `binName` (`[A-Za-z0-9_+][A-Za-z0-9._+-]*`, matching
    `gm_core::tarapp::bin_name`, falling back to `id` for names with spaces
    or special characters); dropped `TryExec=` and `Path=`.
  - Excluded and removed `__MACOSX` and `._*` entries before checking for a
    single top-level folder.
- **`lib/tar-nixpkgs.nix`** (T1): maps `antigravity` / `antigravity-app` →
  `antigravity-hub`, `jetbrains-toolbox` / `jetbrains toolbox` →
  `jetbrains-toolbox`, `syncthing` → recipe `syncthing`, `zen` / `zen browser`
  → built-in `zen`.
- **`checks/tar-app-build.nix`**, **`checks/fixtures/tar/*.tar`** (F11):
  imports 7 deterministic fixture tars flat with `builtins.path`
  (`recursive = false; inherit sha256;`) and **actually builds** 12 derivations
  through `lib.trialApp` in both `patch` and `fhs` modes, asserting `Exec=`,
  `Name=`, `Icon=`, and `$out/bin/<binName>`.
- **`apps.nix`**, **`flake.nix`**, **`checks/trial-app.nix`**,
  **`checks/apps-eval.nix`**: read `apps.tars`, assert no id clashes, expose
  `tars` in `share/gimbal/nixpkgs-apps.json`, add `kind = "tar"` to
  `lib.trialApp`. Double-click MIME defaults are unchanged.

### `gimbal-manager`
- Pure-Rust tar crates matching Gimbal Files (`tar`, `flate2`, `lzma-rust2`,
  `bzip2`, `ruzstd`); `bzip2-1.0.6` allowed in `deny.toml`.
- **`gm-core/src/tarapp.rs`**:
  - F5: `check_hardlink_target` resolves hard links from the archive root.
  - F6: when no candidate is an x86-64 ELF and no shipped `.desktop` names a
    candidate, runs refusal rules first (so `configure`, `Cargo.toml` +
    `scripts/check.sh`, and icon themes with `build.sh` are refused while
    standalone script tools still install).
  - F10 / T7: `command_only = primary_desktop.is_none() && !electron` (no
    longer restricted to a single candidate).
- **`gm-system/src/tarapp.rs`**:
  - F5 / F7: replaced `tar::Archive::entries()` with a bounded raw 512-byte
    streaming header reader (`scan_reader`). Rejects `GNULongName`,
    `GNULongLink`, `XHeader`, and `XGlobalHeader` > 1 MiB **before**
    allocating or reading, counts metadata headers toward `MAX_UNPACKED_SIZE`
    and `MAX_ENTRIES`, skips `XGlobalHeader` (`git archive`), validates hard
    links from root (`check_hardlink_target`) and symlinks relative to parent.
  - F11: `real_downloads_match_expected_table` marked `#[ignore]` and run by
    hand with `--ignored`.
- **`gm-core/src/auto_update.rs`**, **`gm-ui/src/pinned_ui.rs`**,
  **`gm-ui/src/apps_page.rs`**, **`gm-ui/src/app_page.rs`**,
  **`gm-core/src/deb_update.rs`**, **`gm-system/src/deb_update.rs`**,
  **`gm-core/src/page.rs`** (F8 / T9):
  - Removed `Switch::Tar` so tar apps have no do-nothing "Update
    automatically" switch; removed `apps.tars` from `pinned_ui::sync_choices`.
  - Added GitHub release checking (`github_repo_from_url`,
    `from_github_tar_releases`, `tar_github_repo`, `check_tar_github`) picking
    the newest non-draft, non-prerelease release's Linux x86_64/amd64 tar
    asset when present.
  - Added **Set where to check…**, **Forget source**, **Check now**, and
    **Update** (downloads to cache and opens the standard tar preview; never
    auto-installs or auto-stages) on the app page, plus Library row update
    status and Update button. If no matching tar asset exists, reports that
    a newer version exists on GitHub without a matching Linux x86_64 tar asset.
- **`gm-ui/src/tar_ui.rs`** (F1, F10):
  - Tracked a `finished` flag so `reading.force_close()` never trips the cancel
    path; Cancel/Escape during reading still cancel cleanly.
  - When `ask_program`, placed **Starts with** above all other rows with a
    `"Choose a program…"` placeholder, keeping **Install** disabled until a
    program is chosen; if the user picks a different program from the one
    tried, cancels the stale trial and re-runs the screener for the picked
    program.
  - Removed unused `append_line` import and `let _ = append_line;`.
  - Stored `tar_reading` and `tar_form` on `AppsPage` for UI tests.
- **`gm-ui/src/apps_page.rs`** (caught by F11 `gm-ui` test):
  - Added `apps.remove_tar(id).is_some()` to the fake runner's `Job::Remove`.
  - Changed `confirm_remove` to `connect_response(None, ...)` matching the
    other dialogs in `gm-ui`.
- **`gm-ui/src/library_page.rs`** (F9): added `apps.tars` to `imports()`.
- **`gm-system/src/terminal.rs`** (F10): prompts with a numbered list when
  `ask_program` is true in an interactive terminal; refuses and lists choices
  when `--yes` or non-interactive.
- **`gimbald`**: `InstallTar` unchanged (passed review). Added F11 tests in
  `tests/session.rs` for failed update preserving old version/file/GC root,
  patch→FHS retry (`needs-fhs`), and id clash with a `.deb`.

### `gimbal-files`
- Unchanged from `f58db4b`.

## `appimages` audit (F9)

Checked every hit of `appimages` in `gm-core`, `gimbald`, and `gm-ui`:
- **Include `tars`**: `gm-core/src/apps.rs`, `gm-core/src/export.rs`,
  `gm-core/src/generations.rs`, `gm-core/src/restore.rs`,
  `gimbald/src/restore.rs`, `gm-core/src/search.rs` (`things()`),
  `gm-ui/src/apps_page.rs` (`draw`, `any`), `gm-ui/src/library_page.rs`
  (`imports()`, fixed in r1).
- **Intentionally omit `tars`**:
  - `gm-core/src/auto_update.rs`, `gimbald/src/update.rs`,
    `gimbald/src/staged.rs`, `gm-ui/src/weekly.rs`, `gm-ui/src/apps_page.rs`
    (`waiting_things`, `switchable`, `update_jobs`), `gm-ui/src/pinned_ui.rs`
    (`sync_choices`): T9 — tar apps have no automatic updates, auto-staging, or
    pins.
  - `gm-core/src/nixindex.rs` (`appimages`): separate `tars` table (`for_tar`).
  - `gm-core/src/search.rs` (`index.appimages.values()`, `with_imports`):
    tar matching uses `nixindex::for_tar` during preview; there is no
    `tar_attr` index mapping yet.
  - `gm-core/src/starter_apps.rs`, `gm-core/src/local_ai.rs`,
    `gimbal-ai/src/engines/strata.rs`: AppImage-specific starter/Strata code.

## Commands run and outputs

1. **`gimbal-nix` checks**:
   - `nix build --no-link --print-out-paths .#checks.x86_64-linux.trial-app .#checks.x86_64-linux.tar-app-build`: exit 0
     - `trial-app.txt`: `ok: a .deb builds as demo-tool-1.0`, `ok: the same .deb in FHS mode builds as demo-tool-1.0`, `ok: an AppImage builds as demo-2.0`, `ok: a tar builds as demo-tar-3.0`.
     - `tar-app-build-check`: all 12 `ok:` lines (`shipped-patch`, `shipped-fhs`, `gen-patch`, `gen-fhs`, `elec-patch`, `elec-fhs`, `space-patch`, `space-fhs`, `inject-patch`, `inject-fhs`, `git-archive-patch`, `macosx-patch`).
   - `.deb` `.drv` comparison against `b20861724a14019f93997d92bdffc5bd3398ffc2`:
     - `patch_old=/nix/store/1yjj2izj07k5qkfrfgbig4nqxslwifpq-demo-1.0.drv`, `patch_cur=...` (`patch_eq=1`)
     - `fhs_old=/nix/store/zsfapjfwrws6s74cvx1i2haakwa8ymdp-demo-1.0.drv`, `fhs_cur=...` (`fhs_eq=1`)
2. **Real tar builds via `lib.trialApp`** (`~/Downloads`, read-only copies added with `nix-store --add-fixed sha256`):
   - `/nix/store/8iiwy8ipvw0dvxk4l3bh8cdybag9nff9-antigravity-2.42.0` (`Exec=antigravity-app %U`, `Icon=antigravity`, `512x512/apps/antigravity.png`)
   - `/nix/store/2q6ibkdzal3vg18dghj5fc47qs6ziyz2-syncthing-2.1.6` (`Exec=syncthing serve --no-browser --logfile=default`, `Icon=syncthing`)
   - `/nix/store/kvvsglj8b8ylxkczbgpkcpvr7gkf1dwc-spotifast-0.17.2` (`Exec=spotifast %u`, `Icon=spotifast`, `scalable/apps/spotifast.svg`)
   - `/nix/store/vcb0h0gfg4dasfxh9qzbihznjh5s43j7-jetbrains-toolbox-3.9.0.88839` (`Exec=jetbrains-toolbox`, `Icon=jetbrains-toolbox`, `scalable/apps/jetbrains-toolbox.svg`)
3. **Antigravity trial on private headless Mango** (`bwrap --unshare-net --unshare-pid --unshare-uts`, `bwrap`/`passt`/`strace`/`grim` from installed Gimbal Manager's wrapper store paths, `WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=pixman mango`):
   - Captured `ag-screen.png` (182,807 bytes): **Welcome to Antigravity** window rendered cleanly; zero remaining `antigravity-app` processes.
4. **`gimbal-manager` checks** (inside Rust/GTK `nix-shell`, `GIMBAL_DBUS_PROXY=/nix/store/f9jhjw456hrr9bkrj6jmixr5m74l893x-xdg-dbus-proxy-0.1.9/bin/xdg-dbus-proxy`):
   - `cargo fmt --all --check`: passed
   - `cargo clippy --workspace --all-targets -- -D warnings`: passed
   - `scripts/headless.sh cargo test --workspace`:
     - `gimbal_accents`: 2 passed
     - `gimbal_ai`: 277 passed, `tests/sandbox.rs`: 9 passed
     - `gimbal_portal`: `tests/portal.rs`: 2 passed
     - `gimbald`: 4 passed, `tests/session.rs`: 85 passed (including `tar_install_replace_remove_and_rollback_and_bad_fields` and `tar_failed_update_keeps_old_file_clash_refused_and_fhs_retry`)
     - `gm_core`: 575 passed (including F4/F6/F10 tar tests)
     - `gm_network`: 2 passed
     - `gm_system`: 95 passed, 2 ignored (including F5/F7/F10 tar & terminal tests); `apt_bridge`: 3 passed (including `the_view_shows_ubuntu_and_the_stand_ins ... ok`); `export_restore`: 4 passed; `room`: 5 passed; `setuid_debs`: 12 passed
     - `gm_ui`: 373 passed, 2 failed under parallel load (`tests::connect_lists_a_servers_models`, `tests::exit_nodes_by_region_the_fastest_and_the_bar`), both passed immediately when re-run with `--test-threads=1` (2 passed in 2.30s). `tests::m52_tar_preview_refusal_cancel_nixos_first_command_unsure_install_remove` passed.
   - `cargo test -p gm-system -- tarapp::tests::real_downloads_match_expected_table --ignored`: `1 passed; 0 failed` (29.16s).
   - `cargo build --workspace --release`: `Finished release profile [optimized] target(s) in 1m 11s`
   - `cargo deny check`: `advisories ok, bans ok, licenses ok, sources ok`
5. **`gimbal-files` `scripts/check.sh`** (with `poppler-utils` and `cargo-deny`): `all checks passed` (fmt, clippy, workspace tests including 655/655 `fm-ui`, release build, `cargo deny check`).

## Not run

- Interactive end-to-end install inside the Gimbal OS build VM.
- Live GitHub network request against a real tar release (update checking was verified against the fake web layer and unit tests; never auto-installs or auto-stages).
- Full `scripts/headless.sh cargo test -p gm-ui -- --test-threads=1` for all 375 tests in one shot (only the 2 concurrent-load flakes were re-run single-threaded).

## r2 (G1–G10)

- **G1** `tar_ui::open_update`: a file Gimbal downloads keeps its address
  (`gm_system::inspect_tar_from`), replaces the app it was downloaded for, and
  is deleted from the cache afterwards (`Job::Tar { downloaded }`). A newer tar
  starts from the installed app's name, program and menu switch, in the window
  and the terminal; an app that's already here from a tar has "This tar file"
  chosen, not the NixOS version.
- **G2** `tarapp::version_from_url`, `UNKNOWN_VERSION`, `worth_offering`,
  `unknown_version_line`. An updated app is recorded with the release's tag.
- **G3** `deb_update::matching_tar`: the file named like the installed one,
  else the only one that can be meant (Linux x86-64, the app's id, no debug
  files, gnu before musl); otherwise none.
- **G4, G5** `TarForm::trial_program` is set when a trial starts; the switch
  names the chosen program's command.
- **G6** `application.ini` means a window app; else the switch starts on when
  there's an icon.
- **G7** `scan_reader` reads GNU sparse files (its own format, PAX 0.x and 1.0)
  and checks each header's checksum. What's skipped counts toward the 10 GiB.
- **G8** "Only libraries" and "another type of computer" are only for archives
  with nothing to start.
- **G9** `lib/tar-desktop.py` keeps `env NAME=value`; through a shell or
  another program only the file or link placeholder stays. `--test` checks it.
- **G10** `absent` replaces `! grep` in `checks/tar-app-build.nix`; window
  tests `m52_a_tar_update_keeps_the_link_and_the_choices`,
  `m52_a_tar_app_is_told_where_to_check`,
  `m52_the_trial_and_the_switch_follow_the_chosen_program`; terminal test
  `the_terminal_asks_which_program_of_a_tar_to_start` against a real gimbald.

### Run for r2

- fmt, clippy, deny, release build: pass. 11 of 11 Electron helpers match.
- All tests: 1,463 passed, 1 failed, 3 ignored. The one is gimbal-ai's
  `assistant_models_lists_a_servers_models` (not touched here): it frees a
  port and expects nothing to answer on it, and another test's server took it.
  gimbal-ai's 277 tests passed three times in a row right after.
- `real_downloads_match_expected_table --ignored`: ok.
- `nix build .#checks.x86_64-linux.tar-app-build .#checks.x86_64-linux.trial-app`: ok.
- 22 tars through `lib.trialApp`, patch and fhs, 44 of 44 built: Antigravity,
  JetBrains Toolbox, Syncthing, Spotifast, Zen and 17 fixtures.
- A `.deb`'s `.drv` is the same as on `b208617`, patch and fhs.
- Antigravity and Zen, 35 s each on a private display: both show their welcome
  window, nothing left running.

Not run for r2: a real install through the system's gimbald, a real download
through **Update** (the tests use a stand-in), and gimbal-files' check (no
change there).

## Releasing

Release `gimbal-manager`, `gimbal-files`, and `gimbal-nix` together.
