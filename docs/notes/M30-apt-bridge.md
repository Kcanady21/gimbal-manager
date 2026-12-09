# M30: the apt bridge (ArtCraft Launcher), and Plasticity

Built by Claude, Dec 8, 2026 (Kyle: "Build M30 as written"). The brief is
`../gimbal-manager-prompts/M30-apt-bridge.md`. Logs and screenshots are in
`../gimbal-nix-prompts/m30-logs/` (step 0: `step0-*.log`; build VM:
`vm-*.log`, `screens/`).

Version: Gimbal Manager 0.39.0, released Dec 8 (below).

## What was built

- **gm-core `aptbridge`** (no I/O):
  - the stand-ins' argument forms, exactly the launcher's (step 0), with
    anything else refused with exit 100;
  - `dpkg-query -W` (any `${field}` format) and `-S` answered from
    `apps.json`;
  - which packages a bridged app may remove (only its own);
  - where a downloaded `.deb` came from (`assetUrl` + `repos`);
  - pkexec's exit codes: 126 when gimbald says the password wasn't given;
  - History's words: "ArtCraft Launcher installed PhotoCraft 0.24.3." and,
    after going back, "ArtCraft Launcher will see photocraft 0.24.2 again and
    offer the update".
- **gimbald:**
  - `InstallMany` takes `updated_by`, refused unless it's on gimbal-nix's
    bridge list;
  - those installs are marked in `apps.json` (`updatedBy`), and Gimbal's own
    `.deb` update keeps the mark;
  - History says who asked, with the app's name from the `.deb`'s desktop
    file (gimbald's path gets `tar` for that);
  - going back adds what each launcher will see.
- **gm-system:**
  - the view (`aptbridge.rs`);
  - **`gimbal-apt-bridge`** (`run APP -- PROGRAM`, `stand-in NAME ARGS`).
    It's installed unwrapped, with bubblewrap's path built in
    (`GIMBAL_BWRAP`), so Gimbal Manager's GTK settings don't reach the
    launcher.
  - Each stand-in call is logged to `~/.cache/gimbal-apt-bridge/<app>/calls.log`.
- **The view** (bubblewrap, as the person, not a sandbox):
  - `--dev-bind / /`, the whole system as it is;
  - `/etc/os-release` says Ubuntu (bound over the file NixOS's symlink
    points at);
  - `/usr/bin` is `~/.cache/gimbal-apt-bridge/<app>/bin`. It holds `env`,
    the four stand-ins (`apt-get`, `dpkg`, `dpkg-query`, `pkexec`) and
    **copies of the app's own `.deb` programs** (the launcher and its
    `craft-ai-mcp` gateway);
  - `/usr/bin` goes first on PATH.
- **The Library and the weekly check (AB4):**
  - bridged apps say "Updated by ArtCraft Launcher";
  - Gimbal's Update button stays as the fallback;
  - the weekly notification leaves them out.
- **gimbal-nix:**
  - `lib/apt-bridge.nix`: the hand list, `artcraft-launcher` only, in the
    index as `aptBridge`;
  - **the `.deb` import's bridge wrapper** (`lib/deb-app.nix`). The listed
    programs (`artcraft-launcher`) start through `gimbal-apt-bridge run`.
    `libexec/gimbal-apt-bridge/` holds:
    - `usr-bin/` (links to each program's real file, which the bridge
      copies);
    - the view-only entry (the usual GTK settings, then
      `/usr/bin/artcraft-launcher`);
    - `.direct` (the program as before, used when the bridge isn't there);
  - **`/usr/bin/artcraft-launcher`** on the system is a link to the
    system's (bridged) program while the app is installed, and is removed
    with it (tmpfiles `L+`/`r` rules);
  - `lib/deb-updates.nix`: Plasticity, the launcher and the Craft apps on
    their GitHub releases;
  - `CHANGELOG.md`: 0.39.0, and "Gimbal OS 60974c3." under 0.38.0.

## Different from the brief, or found while building

- **Stand-ins are small scripts, not argv[0] multi-call.** Each
  `/usr/bin/<name>` in the view runs
  `GIMBAL_APT_BRIDGE=<app> gimbal-apt-bridge stand-in <name> "$@"`, so the
  app id goes along even when the launcher clears its environment.
- **The view mounts with `--dev-bind`.** Plain `--bind` mounts without
  devices, so the launcher couldn't open the graphics card ("Permission
  denied" on renderD128). Apps the launcher opens run in the view too and
  need the GPU.
- **Self-update needs `/usr/bin/artcraft-launcher`** (AB2). ArtCraft's
  `craft-update` (`self_update/detect.rs`) updates itself only when
  `current_exe()` is exactly `/usr/bin/<id>`; anything under `/nix` counts
  as "the system's to update". It then fell back to opening the download
  in the browser. So the view's `/usr/bin` holds a **copy** of the
  launcher's real file. A store path can't stand in, since the program
  would see where it really is.
  - The copy is refreshed when the package changes: at each start, and by
    the stand-in after any install it asked for. The launcher's restart
    after its own update therefore starts the new version.
  - The gateway `craft-ai-mcp` is copied beside it, where the launcher
    looks for it.
- **Autostart:** the launcher writes `Exec="/usr/bin/artcraft-launcher"`
  (the path it runs as). The fixes:
  - the bridge rewrites it to `artcraft-launcher` when a run ends;
  - the system's `/usr/bin/artcraft-launcher` link makes the path work
    regardless. A launcher restarted by its own update outlives the `run`
    that would rewrite the entry.
  - A rewrite at login can't help: systemd turns autostart entries into
    units before any login service runs. A login service was tried and
    dropped for this reason.
- **Downgrades from the launcher don't exist for `.deb`s.** ArtCraft
  refuses them itself ("Going back to an older version of PhotoCraft isn't
  available for this kind of install yet", `versions.rs no_way_back`), on
  Ubuntu too. Check 3's downgrade was done through the bridge with the
  launcher's own command form (`--allow-downgrades`, two files), and by
  putting 0.24.2 in through Gimbal; the launcher then updated it.
- **Batching:** launcher 0.20.7 runs its jobs one at a time, so three
  installs made three calls, each with one password and one rebuild. The
  batched form (several files in one `apt-get install`) was sent through
  the real bridge: one rebuild (system 401 → 402), "Installed 2 apps".
- **Removing a Gimbal-installed Craft app from the launcher is refused**,
  as the brief says ("wordcraft was installed by Gimbal Manager, not
  through this app; remove it in Gimbal Manager's Library."). The launcher
  shows only "the system installer stopped with error 100": it doesn't
  show stderr. Once the launcher updates such an app, it's the launcher's.
- **Removals' History records** still read "Removed … (anicraft)";
  only installs say who asked, as the brief asks.
- **The launcher's AI agents setting is behind ArtCraft's `AI-MCP` flag**,
  off by default in 0.20.7. It was turned on in the VM with
  `~/.config/ArtCraft/flags.toml` (`[flags]` `AI-MCP = true`), as on Kyle's
  Ubuntu desktop.
- **The gateway copy** (`~/.config/ArtCraft/mcp/bin/craft-ai-mcp`) is
  Nix-patched and needs the store paths it was built with. The launcher
  copies it again at every start, so it follows updates. After a Gimbal OS
  update and a cleanup of earlier systems, the copy works again once the
  launcher has started.
- **The launcher's app list (AB5)** names
  `/run/current-system/sw/bin/<app>-cli`, which stays valid across
  updates.
- **Plasticity (step 0 item 5):** no bridge. Its `.deb` has no install
  scripts and the app doesn't drive apt. Gimbal's `.deb` update check is
  its updater (`lib/deb-updates.nix`).
- **The VM's display stopped updating** after some installs the launcher
  drove itself. The bar clock froze and windows stopped redrawing;
  Mango, Noctalia and the launcher kept running, and a re-login cleared
  it. Not reproduced:
  - the same install from a shell through the bridge;
  - a plain gimbald install with the launcher open;
  - a plain system switch.

  It looks like the VM's virtual GPU, not the bridge; watch for it on the
  laptop. The later VM checks ran the launcher on software Vulkan
  (`VK_DRIVER_FILES=…lvp_icd…`), which didn't avoid it every time.

## Checks

- **`scripts/check.sh`** passes (`m30-logs/check.log`).
  - gm-core: the stand-ins' forms and answers, refusals, exit codes, where
    a download came from, History's words and the going-back note.
  - gimbald: bridged installs are marked, only listed apps may ask,
    History's wording, Gimbal's own update keeps the mark.
  - gm-system: the view's arguments, the program copies, autostart; the
    stand-ins' answers through the real binary (`tests/apt_bridge.rs`).
  - UI: the Library's "Updated by ArtCraft Launcher".
- **Build VM**, real launcher and real Craft releases:
  1. **The launcher starts through the bridge** (`bwrap --dev-bind …`) and
     picks `.deb` (Auto). It lists the installed apps through
     `dpkg-query -W`.
  2. **Installs:**
     - GridCraft and VectorCraft from the launcher, each one rebuild,
       marked, with their download address;
     - three more (CADCraft, AniCraft, DeckCraft) one call each;
     - two files in one call: one rebuild;
     - WordCraft opened from the launcher.
  3. **PhotoCraft 0.24.2 → 0.24.3** from the launcher's Update. The
     downgrade is above.
  4. **Cancel:** with the VM's test rule asking, Cancel on Gimbal's
     password prompt gave 126 and "Install cancelled"; nothing changed.
  5. **Remove and reinstall:** VectorCraft removed and reinstalled from the
     launcher. WordCraft (Gimbal-installed) was refused, as above.
  6. **Self-update:**
     - launcher 0.20.6 offered "Update and restart", installed 0.20.7
       through the bridge, and restarted as 0.20.7 in the view;
     - the launcher is then marked `artcraft-launcher`;
     - its start-at-login entry as written (`/usr/bin/artcraft-launcher
       --hidden`) starts it through the bridge.
  7. **Agents:**
     - with the switch on, the gateway copy and `apps.json` are written;
     - a stand-in MCP client listed the 6 apps, found WordCraft's tools,
       and had WordCraft write
       `~/Documents/ArtCraft/Agents/WordCraft/m30-gateway-test.docx`
       (WordCraft only writes under its agents folder);
     - after changing PhotoCraft's version, PhotoCraft's `doc_new` still
       worked through the gateway.

     **Claude Code (Haiku) and OpenCode (DeepSeek 4.1 Flash) haven't run
     yet:** they need Kyle to sign in in the VM.
  8. **The Library:**
     - "Updated by ArtCraft Launcher", the launcher itself included after
       its own update;
     - the weekly notification counted 1 app (Plasticity), not PhotoCraft;
     - with the launcher closed, the Library's Update took PhotoCraft to
       0.24.3, keeping the mark, and the launcher showed it current;
     - Remove (AniCraft) in the Library worked and the launcher noticed.
  9. **History:**
     - "ArtCraft Launcher installed AniCraft 0.3.0.";
     - going back past it removed AniCraft. The record says "ArtCraft
       Launcher will see that anicraft isn't installed." and the launcher
       offered it as not installed.
  10. **Outside the view:** a normal shell sees `ID=nixos`, no apt or dpkg,
      and in `/usr/bin` only `env` and the `artcraft-launcher` link.
  11. **Plasticity:**
      - Gimbal's check found 26.2.13;
      - the Library's Update installed it (patch mode), and it starts as
        26.2.13;
      - its renderer crashes in the VM, as 26.2.12 did in step 0: it needs
        real graphics.

**Not seen:** the real agent runs (above), Plasticity drawing a model, and
any of this on real hardware.


## Released

Dec 8 as v0.39.0. Kyle: "You can just release", and he moves testing to a
real Gimbal OS machine (his main desktop) instead of the VM.
- tag `v0.39.0` at `3d02b5c`, main pushed;
- gimbal-nix main=stable=`5a0ed30` (with `846ad70`), relocked
  (`m30-logs/relock.log`);
- `deploy-release.log`: `is5cdrhi4…-gimbal-manager-0.39.0`, the same build
  as the last VM-tested one. No failed units; the VM's test rules, imports,
  launcher files and `/usr/bin` link are gone (`vm-12-cleanup.log`);
- `publish-cache-5a0ed30.log`: signed (`gimbal-cache-1`);
- the VM powered off.

The real Claude Code and OpenCode runs (check 7) move to real hardware with
the rest of the field testing. CHANGELOG.md's 0.39.0 section has no "Gimbal
OS <commit>." line yet; the next release adds `5a0ed30`.
