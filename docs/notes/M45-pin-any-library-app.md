# M45: every Library app can be pinned

Brief: `../gimbal-manager-prompts/M45-pin-any-library-app.md` (Dec 13, 2026,
from Kyle). Built Dec 15, 2026 by DeepSeek V4.1 Flash (Ollama Cloud), for
**0.58.0** (Cargo.toml is still 0.57.0; release commits bump it). Both parts
committed locally; Kyle pushes.

## What changed

### Part B: Gimbal Manager

- **Every Library app has the switch** (R1).
  `gm_core::auto_update::switch_for` returns a switch for every Library kind:
  Flatpak, `.deb`, AppImage, NixOS app (`Nix`), recipe (`Recipe`: Docker,
  Tailscale, R, Steam, …; Maya keeps `Maya`) and translated install command
  (`Translated`). Core pieces (desktop, Noctalia and the login screen, Mango,
  Gimbal Manager, Gimbal's built-in apps, kernel, Mesa, firmware) aren't
  Library rows and have none. The Library and app page no longer say "Updates
  with Gimbal OS" for Library apps (`page.rs`: "Set up by Gimbal", "… · from
  NixOS", "… · from an install command"); Local AI's engine rows are not
  Library apps and keep their line.
- **Off means pinned** (R2, R5). The saved `off` choice in
  `auto-update.json` is still the person's choice; `apps-pinned.json` beside
  `apps.json` is the machine's pin record, written by gimbald (system kinds)
  and by the fake/stand-in in UI tests. Turning the switch back on removes
  the entry and nothing installs at that moment.
- **`gm-core::pinned`** (new, no I/O):
  - reads/writes `apps-pinned.json`: `{ "<attr or recipe id>": { "rev",
    "narHash", "version" } }` (pretty JSON, removed when empty). `.deb`s,
    AppImages, Flatpaks and Maya pin as marker entries with empty `rev` and
    `narHash` (they have no NixOS package set);
  - reads the locked inputs from an installed `flake.lock` (or gimbal-nix's
    own), and the index's new `inputs` map: `nixpkgs`, `nixpkgs-unstable`,
    `nixpkgs-docker`, `nixpkgs-tailscale`, `nixpkgs-r`;
  - picks each app's input: a "latest" NixOS app → `nixpkgs-unstable`, a
    stable one → `nixpkgs`; Docker, Tailscale and R their own inputs; other
    recipes by track; an install command → `nixpkgs`. `entry_for` makes the
    pin entry at the app's current version from the set it already builds
    from — so pinning names the existing store path and causes no rebuild or
    download;
  - `valid_pin` checks a revision/hash look like a NixOS flake pin before
    gimbald trusts a caller of `UpdatePinned`;
  - per-app check answers (`PinnedCheck`: `Update available: A → B`,
    `Up to date (V)`, `Couldn't check for an update: …`) and each kind's
    current version (index's `version`/`latestVersion` for NixOS apps and
    recipes, Docker/Tailscale/R versions now in the index, translated
    command's packages, `.deb`/AppImage versions);
  - `newest_for` / `check_system`: compares a pinned NixOS app, recipe or
    install command against the newest Gimbal OS's index and names the
    newest package set (`inputs`) for Update.
  - `auto_update::pinned_text`, `is_pinned`, `unpinned`, and `merge(apps,
    staged, pinned)` which leaves pinned `.deb`/AppImage updates out.
- **gimbald** (`crates/gimbald/src/pinned.rs`, new):
  - new D-Bus job method **`SetPinned(a(ss))`** (`"pin"`/`"unpin"`): writes or
    removes entries in `apps-pinned.json` (atomic write, 0644; removes the
    file when empty), drops the app's old hold (a pin beats a hold), logs
    "Pinned X" / "Unpinned X", refuses ids that aren't installed.
    **No rebuild, no download.** Polkit action
    `io.github.kcanady21.gimbal.pin-apps` (policy defaults
    `auth_admin_keep`); `nix/gimbald.nix`'s polkit rule allows members of
    `wheel` without a password for `stage-updates` and `pin-apps`, because
    nothing is rebuilt or downloaded. Why a new action: `manage-apps` covers
    installs and rebuilds (password); pinning and unpinning only edit a JSON
    file, so admins need no prompt, and without the module rule the policy
    still asks.
  - new D-Bus job method **`UpdatePinned(s id, s rev, s narHash, s
    version)`** (R4/B5): requires the app to be installed and pinned and the
    pin to be valid, rewrites that app's entry (and a NixOS app's version in
    `apps.json`), clears its hold, rebuilds and switches through the usual
    job flow with the `manage-apps` action (password), and puts `apps.json`,
    `apps-pinned.json` and `apps-held.json` back if the build fails. Success
    leaves the app pinned at the new version ("… is updated to version X and
    still pinned."). A failed build says nothing was changed, with the build
    log under Details.
  - `.deb`/AppImage updates through their usual jobs bump a pinned app's
    marker version (`mark_version`); removal deletes the pin entry
    (`remove_entry`).
  - `held.rs`/`update.rs`: pinned apps are left out of holds and out of the
    staged merge; the prepare only builds unpinned staged updates and Update
    now installs only those; `SetChannels` keeps a pin beating the channel.
  - `apps-pinned.json` is part of machine configuration: added to
    `generations::FILES`, `export::CHOICE_FILES`, restore's
    `choice_words` ("Your pinned apps") and restore accepts the file.
- **Flatpaks** (`gm-system/src/flatpak.rs`, `gm-ui/src/flatpak_ui.rs`):
  - `Flatpak::mask` / `unmask` run `flatpak mask [--remove] --system|--user
    <id>` in the app's own installation; pinning masks the app, unpinning
    unmasks it. `pending_updates` and the row's normal Update button skip
    pinned Flatpaks.
  - **Verified in a scratch user installation** (`FLATPAK_USER_DIR=/tmp/
    gimbal-m45-fp`, never Kyle's): an explicit `flatpak update <ref>` of a
    masked ref says "Nothing to update." and doesn't update it; unmasking and
    updating works. Therefore `Flatpak::update_pinned` always unmasks,
    updates only that ref, and masks again — even if the update failed (the
    mask is put back on every path). Tested with the Flatpak stand-in too.
- **Gimbal Manager UI** (`crates/gm-ui/src/pinned_ui.rs` new;
  `apps_page.rs`, `app_page.rs`, `flatpak_ui.rs`, `weekly.rs`):
  - Every Library row has the switch and the app page's **Update
    automatically** switch (with a subtitle saying what off means).
  - A pinned row shows R7's words: "Pinned at X. It won't get updates,
    including security fixes, until you update it." It has **Check for
    update**; once a check finds a newer version the row also shows **Update**
    (blue suggested button) and "Update available: A → B"; otherwise
    "Up to date (V)"; a failure explains why. The result stays on the row
    until the next check. Unpinned rows have no Check for update button.
  - Check for update runs that kind's existing check for just that app,
    ignoring caches: Flatpak against Flathub; `.deb` against its source;
    AppImage its update source; Maya via `gimbal-maya`; NixOS app, recipe
    and translated command against the newest Gimbal OS's index. Update runs
    only that app and keeps it pinned: gimbald's `UpdatePinned`, Flatpak's
    unmask/update/mask, Maya's own update, and the existing `.deb`/AppImage
    jobs (which bump the marker version).
  - **Where the newest index comes from (B4)**: `library_page::latest` finds
    the newest published Gimbal OS revision. If it is the installed system's
    revision, Gimbal Manager reads the installed
    `/run/current-system/sw/share/gimbal/nixpkgs-apps.json`. Otherwise it
    reads `~/.cache/gimbal-manager/nixpkgs-apps-<rev>.json`; if that isn't
    there it runs `nix build <gimbal-nix origin>@<rev>#packages.x86_64-linux.
    nixpkgs-index` (Part A's new package) with `--no-link`, reads the
    index's `share/gimbal/nixpkgs-apps.json` and caches it. If none can be
    had it falls back to the installed index. `GIMBAL_MANAGER_NEWEST_INDEX`
    is the test override; the fake source uses `newest-nixpkgs-apps.json`
    else `nixpkgs-apps.json`. The newest index's `inputs` is the Update
    target's package set.
  - **Check for updates** (the button and background `--check-updates`),
    **Update all**, the Saturday window (checks, downloads, staging, Maya and
    Flatpak updates) and the weekly notification all skip pinned apps
    entirely; they log "`id`: pinned; skipped". A pinned NixOS app or recipe
    keeps its store path across Update now and the prepare (Part A).
    apt-bridge `.deb`s got the switch too to follow R1; the weekly logic
    still leaves `updated_by` apps to their own launcher.
  - **R6**: M40's saved `off` choices become pins at their current version
    (`pinned_ui::sync_choices` when the Library is built; `weekly::sync_pins`
    before the weekly run/Gimbal OS update; old off Flatpaks get masked once
    per session). Maya remains off/pinned by default for a new setup until
    switched on; a pre-M40/M40-set-up Maya stays on.
  - **R8**: turning "Update apps automatically" off asks once:
    "Turn off automatic updates for every app?" — "Every Library app will be
    pinned at its current version. It won't get updates, including security
    fixes, until you update it yourself." with **Cancel** and **Turn off and
    pin all**. Confirming sets every switch off, pins every system app in one
    `SetPinned` call and masks every Flatpak; Cancel changes nothing. Turning
    it on unpins every app (removes pin entries and masks).

### Part A: gimbal-nix

- **`apps.nix`**: takes `appsPinnedFile` (passed like `appsFile`/
  `appsHeldFile`), `inputRevs` and `rollingFor`.
  - Filters pin entries with a real `rev` and `narHash`, fetches each pinned
    revision by `fetchTree` (pure, by narHash) and builds the app's package
    from it. A **pin beats a hold** and a pin beats the latest/stable
    channel: pinned ids are removed from `held`, and `setFor` checks
    `pinnedSets` first. Unpinned latest apps still move with the rolling set.
  - **Recipes pin their package, not the module** (A3): Docker and Tailscale
    take `pinnedSet.docker` / `pinnedSet.tailscale` with Gimbal OS's modules
    unchanged; R's `gimbal-r` is built against the pinned snapshot; Maya's
    and Camofox's packages build from the pinned set. No recipe had to be
    listed as unsafe.
  - **Translated install commands** (A4): every program, library and
    assistant-picked package of a pinned command comes from its pinned set
    as one unit (Debian-name mappings are evaluated against the pinned set).
  - The index carries `inputs` (all five locked package sets' rev/narHash)
    and Docker/Tailscale/R package versions for the per-app check, without
    offering them a latest/stable choice.
- **`flake.nix`**: `appsPinnedFile` passed to machine configurations and
  nulls elsewhere; `inputRevs` module arg; new
  `packages.x86_64-linux.nixpkgs-index` (the reference system's index, for
  Gimbal Manager's newest-index check); new checks `apps-pinned` (eval) and
  `apps-pinned-vm` (NixOS VM).
- `recipes/{docker,tailscale,r,maya,camofox}.nix` use
  `config.gimbal.recipePkgs.<id>` when present.

## Checks

- `scripts/check.sh` passed: fmt, clippy `-D warnings`, the tests on a
  private headless Mango, the release build and `cargo deny` (cargo-deny
  0.21.0; `advisories ok, bans ok, licenses ok, sources ok`). **1,062 tests
  passed, 0 failed, 1 ignored**: gm-ui 280 (+ `exit_node_cmd` 2), gm-core
  475, gimbal-ai 139, gimbald session 75 (+3 unit), gm-system 75 unit (1
  ignored) + 3 `apt_bridge` + 4 `export_restore`, gimbal-accents 2,
  gm-network 2, gimbal-portal 2. (The first run failed only linking gimbal-accents'
  test binary because this build shell lacked the Nix library path; with
  `LIBRARY_PATH` set from the dev shell's `NIX_LDFLAGS`, the second run
  passed all steps except `cargo deny` not being on that shell's PATH;
  `cargo deny check` with cargo-deny on PATH passed.)
- New tests:
  - `gm-core::pinned` (4): the file round-trips and keeps its schema; each
    lock input and index inputs; each kind takes its own input and marker
    entries; the system check finds a newer version and its source (NixOS
    app, recipe, translated command) and rejects bad pins.
  - `gm-core::auto_update` (updated/added): every Library kind has the
    switch; R7's exact words; pinned apps are skipped from `unpinned` and
    the staged merge; M40's saved off choice carries over (R6).
  - `gm-system::flatpak`:
    `masks_skip_updates_and_a_pinned_update_unmasks_updates_and_masks_again`
    (masked explicit update stays, pinned Update unmasks → updates → masks,
    failed update re-masks).
  - `gimbald` session tests (3): `pinning_writes_the_pin_no_rebuild_and_
    beats_a_hold` (latest app pins unstable, stable app pins nixpkgs, `.deb`
    marker, a held app's hold is dropped, unpin removes one, unknown id
    refused, rebuild count unchanged);
    `updating_a_pinned_app_rewrites_its_entry_rebuilds_and_puts_it_back_on_
    failure` (rebuild once, stays pinned, `apps.json` version follows, bad
    pin refused before building, failed switch restores old entry/version);
    `a_pinned_app_is_left_out_of_the_staged_merge` (pinned `.deb`/AppImage
    left out of the prepare and Update now, unpinned one installs).
  - gm-ui: `a_flatpak_has_update_automatically_and_update_still_works_when_
    off` (M45 pinned Flatpak: mask on off, R7 words, Check for update finds
    Flathub's newer version, Update unmasks/updates/masks and stays pinned,
    switch on unmasks and installs nothing; NixOS app has the switch and no
    "Updates with Gimbal OS"), `maya` default-off/carry-over tests,
    `deb_updates_built_into_the_prepare_say_ready_and_update_now_is_offered`
    now pins and hides "Ready", `update_apps_automatically_sets_every_app`
    (R8 confirmation: Cancel changes nothing; confirm pins every app and
    masks both Flatpaks; all on unpins and unmasks),
    `every_library_app_has_a_switch_for_all`,
    `a_pinned_nixos_app_checks_for_updates_and_updates_staying_pinned` (R6
    carry-over, entry, R3 available/update/up-to-date, R4 Update stays
    pinned, switch on unpins), `a_pinned_row_says_up_to_date_and_an_unpinned_
    row_has_no_check_button`.
- **gimbal-nix checks**:
  - `nix build .#checks.x86_64-linux.apps-pinned` passed
    (`/nix/store/y3n990cpqmdarjfmfr9nzz1z1wmvg8gf-apps-pinned.txt`):
    pinned latest OpenCode stays at the stable set's 2.3.0 rather than the
    rolling 2.5.0; unpinned latest Discord moves to the rolling 1.0.171;
    pinned OrcaSlicer beats its hold (its package comes from the stable
    pinned set, not the held revision's set); pinned Docker and Tailscale
    packages are the pinned set's (29.10.1, 1.106.3); pinned install
    command's ripgrep comes from its
    pinned set; Docker's pinned set differs from the rolling one; the index
    carries the package-set revisions and Docker's version without a
    channel choice.
  - `nix build .#checks.x86_64-linux.apps-pinned-vm` passed
    (`/nix/store/gmch8hikijfhddmj0nvsxa2hp0jj578f-vm-test-run-apps-pinned-vm`):
    Docker and Tailscale pinned to the stable set while the rolling inputs
    differ; dockerd runs the pinned binary and `docker run hello-world`
    works; tailscaled runs the pinned binary, `tailscale version` matches
    and `tailscale status --json` answers in a signed-out state.
  - `nix build .#packages.x86_64-linux.nixpkgs-index` evaluates.
  - `nix flake check --no-build` passed (exit 0) on the clean committed
    gimbal-nix tree (before the commit the installer ISO refuses an
    uncommitted tree, as designed).
- **A1: pinning causes no rebuild** (checked on the reference machine with
  scratch files under `/tmp/gimbal-m45-paths/{before,after}`): before
  pinning and after adding
  `apps-pinned.json` for LocalSend at its current latest revision, LocalSend's
  store path was the same
  `/nix/store/wkf0hpqkyij3m0893vh16k26c1pji7ni-localsend-1.18.0`, and the
  whole system's toplevel derivation was the same
  `/nix/store/qi3i3aas6jlk5qchq7pjzmal51g38d9l-nixos-system-gimbal-reference-26.11.20261214.58ac2f0.drv`.
- **Live UI screenshots** (`docs/notes/m45-shots/`): debug build of Gimbal
  Manager on a private headless Mango (`WLR_BACKENDS=headless`, private
  D-Bus session), with `GIMBAL_MANAGER_FAKE_APPS` pointing at scratch apps
  under `/tmp/gimbal-m45-live/apps`: Moonlight + Spotify pinned at
  6.2.0/1.2.95, Firefox on, newest index having Moonlight 6.3.0 and Spotify
  still 1.2.95, package-set inputs in `newest-nixpkgs-apps.json`. A second
  scratch fixture with all switches on captured R8. Clicks went through
  M33's `vp` virtual pointer; pictures with `grim` on the headless output.
  Nothing under Kyle's real `~/.config`, `/etc/nixos` or Flatpak
  installation was touched.
  - `01-pinned-and-unpinned.png`: unpinned Firefox with the switch on; pinned
    Moonlight and Spotify with R7's words, Check for update, and switches
    off.
  - `02-check-available.png`: Moonlight after Check for update: "Update
    available: 6.2.0 → 6.3.0" and the blue Update button on the pinned row.
  - `03-check-up-to-date.png`: Spotify after Check for update: "Up to date
    (1.2.95)".
  - `04-r8-confirm.png`: R8's confirmation after turning "Update apps
    automatically" off (all three apps were on): "Turn off automatic updates
    for every app?" with Turn off and pin all / Cancel.
  - `05-all-pinned.png`: after confirming: all three switches off, every row
    pinned with R7's words and Check for update; scratch
    `apps-pinned.json` got entries for all three and `auto-update.json`'s
    `off` list has all three.

  ![Pinned and unpinned rows](m45-shots/01-pinned-and-unpinned.png)
  ![Check for update: available, with Update](m45-shots/02-check-available.png)
  ![Check for update: up to date](m45-shots/03-check-up-to-date.png)
  ![R8 confirmation](m45-shots/04-r8-confirm.png)
  ![All pinned after confirming](m45-shots/05-all-pinned.png)

## Notes and decisions

- **Apt-bridge `.deb`s** show the switch too (R1 says every Library app);
  their weekly update still skips `updated_by` apps because their own
  launcher updates them (M30).
- **Update on a pinned row for NixOS apps/recipes/translated** uses the
  newest Gimbal OS index's `inputs` as the new pin (B5); the Update button
  only appears when the check found a newer version with a valid package
  set. `.deb`/AppImage Update uses the existing downloaded-update job;
  Flatpak's Update unmasks/updates/masks; Maya's uses HANDOFF-20's update.
- **Version**: Cargo.toml stays 0.57.0; the release commit will set 0.58.0.
- **Not done in this build**: no real gimbald/Flatpak/system pin was run on
  Kyle's live desktop; Flatpak behavior was verified in a scratch user
  install and with the stand-in; the real UI was exercised with the fake
  apps source on a private display. The brief's full VM with the test
  gimbald across every kind was replaced by gimbald session tests (pin
  NixOS app/`.deb`, recipe pin wiring in gimbal-nix checks/VM, Flatpak + UI
  checks) and the gimbal-nix checks above; no real recipe or app's store
  path was rebuilt on Kyle's machine.

## What Kyle checks after release

1. Library: every app row (Flatpak, `.deb`, AppImage, NixOS app, recipe
   including Docker/Tailscale, install command) has **Update automatically**;
   no row says "Updates with Gimbal OS".
2. Turn one NixOS app's switch off: the row says "Pinned at VERSION. It
   won't get updates, including security fixes, until you update it." with
   **Check for update**; `cat /etc/nixos/apps-pinned.json` has its entry and
   the build didn't rebuild anything (no password asked). Turn it back on:
   the entry goes.
3. With it pinned, click **Check for updates** (the Library button): the
   pinned app is skipped ("pinned; skipped" in the weekly log) and not
   marked waiting. **Update now** (or the nightly prepare) leaves its store
   path alone.
4. Click the pinned row's **Check for update**: it says "Up to date (V)" or
   "Update available: A → B"; if found, **Update** asks for the password
   once, installs only that app, and the row is still pinned at the new
   version.
5. Turn a Flatpak's switch off: `flatpak mask --system <id>` (or `--user` for
   a user Flatpak); Check for update + Update work and it stays masked;
   turn the switch on to unmask.
6. Turn "Update apps automatically" off: ask once ("Turn off and pin all"),
   Cancel changes nothing; confirming pins every Library app and masks
   Flatpaks; turning it on unpins them all.
7. A `.deb` or AppImage pinned in M40 (off) shows as pinned after the
   update, and the weekly run skips it; an app switched off before M45
   carries over as pinned. Maya stays off/pinned until turned on.
8. Export & restore, History: `apps-pinned.json` is included, restored and
   goes back with a generation.
