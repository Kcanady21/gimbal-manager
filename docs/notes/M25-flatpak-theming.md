# M25: Flatpak apps follow Noctalia's style

Built by Claude on Dec 8, 2026, after Kyle said "Build as written". The
brief is `../gimbal-manager-prompts/M25-flatpak-theming.md`. Kyle left Qt
out on Dec 8 ("For now actually we can just leave out the QT theming"); the
brief's "Later: Qt" section keeps what step 0 found. Logs and screenshots
are in `../gimbal-nix-prompts/m25-logs/`.

Version: Gimbal Manager 0.34.0, local and not released. gimbal-nix has a
local commit too. At release, relock only the gimbal-manager input.

## What was built

- **gm-core `theming.rs`:**
  - `theming.json`: `{"flatpak": true}`. No file, or an unreadable one,
    counts as on.
  - The override file both ways (`with_entries`). Only
    `xdg-config/gtk-3.0:ro` and `xdg-config/gtk-4.0:ro` in `[Context]
    filesystems` are added or removed. Everything else stays where it was.
  - If the file already names either folder in any way, that entry is left
    alone and not added again. That covers the person's own
    `!xdg-config/gtk-4.0` block and a read-write entry that already gives
    more.
  - An emptied `filesystems` line, an emptied `[Context]` section and an
    emptied file all go.
  - `blocked()`: the folders the person blocked for every app. The switch's
    subtitle names them.
  - The page's words.
- **gm-system `theming.rs`:**
  - the two paths: `~/.config/gimbal/theming.json` and
    `~/.local/share/flatpak/overrides/global`;
  - reading and writing them; a file left empty is removed;
  - `apply_theming` for `gimbal-manager --apply-theming`.
- **gm-ui:**
  - the **"Flatpak apps use this style"** switch row, last in Appearance →
    Style, with the subtitle "GTK apps from Flathub follow Noctalia's
    colors. Apps already open change when they start again.";
  - `--apply-theming`, which opens no window.
- **M23's portal fix** (see "Found on the way").
- **gimbal-nix `laptop-apps.nix`:**
  - **`gimbal-flathub`** no longer stops early when Flathub is already set
    up. After setting up the remote (or finding it), it installs
    `runtime/org.gtk.Gtk3theme.adw-gtk3{,-dark}/<arch>/3.22` system-wide
    when missing. It retries 5 times; on failure it tries again at the next
    boot.
  - **`home.activation.gimbalFlatpakTheme`** runs `gimbal-manager
    --apply-theming || true` after every switch, which includes every boot
    through `home-manager-<user>.service`. A failure only leaves Flatpak
    apps in Adwaita's look.

## Different from the brief

- **TH5:** "a user service at login" became a Home Manager activation step,
  the way `--apply-shortcuts` already runs. It runs at every boot and after
  every switch, for every person.
- **The switch ignores a "change" to the value it already has.** Without
  that, the switch re-reported being put back after a failed save, and the
  error message vanished; the headless test caught it. The title-bar
  switches already work this way.

## Checks

`scripts/check.sh` passes (`m25-logs/check.log`; again with the portal fix, `check-portal-fix.log`): fmt, clippy, 307 gm-core
tests (7 new), 48 gm-system tests (1 new), 161 UI tests (1 new:
`appearance_flatpak_apps_follow_the_style`), the release build and cargo
deny.

**Build VM** (a `#gimbal` stage with autologin; gimbal-manager
`hg3jwrzc…-0.34.0`):

1. **Boot path** (`deploy-vm.log`, `vm-1-boot.log`):
   - the switch to the stage installed `adw-gtk3-dark`; `adw-gtk3` was
     already there;
   - Home Manager wrote the override with no `theming.json` (on by
     default);
   - after a reboot, `gimbal-flathub` did nothing in 0.1 s and the override
     was still in place.
2. **Apps** (`screens/m25-b.png`):
   - gedit (GTK 3, GNOME 51 runtime) and Flatseal (GTK 4, GNOME 50) in
     Noctalia's colours in dark: navy, with a yellow accent in Flatseal.
   - `noctalia msg theme-mode-set light` while both were open:
     - **Flatseal switched live**;
     - **gedit switched only partly** (light header, dark window);
     - after a restart, both were fully light in Noctalia's colours.
3. **The switch** (`screens/m25-gm.png`, `vm-2-switch.log`), clicked in
   Gimbal Manager:
   - **Off** with only our entries: `theming.json` said false and the
     override file was removed.
   - With a foreign entry written by `flatpak override --user
     --filesystem=xdg-music:ro`:
     - on gave `xdg-music:ro;xdg-config/gtk-3.0:ro;xdg-config/gtk-4.0:ro;`,
       which `flatpak override --user --show` reads back;
     - off gave `xdg-music:ro;` again.
   - **Off, apps restarted** (`screens/m25-off-apps.png`): Flatseal and
     gedit were back to Adwaita's dark grey. The gedit header measured
     34,34,38; it had been 21,22,46 with the switch on.
4. **The login hook** (`home-manager-kyle` restarted, as at boot):
   - off: the override was unchanged (foreign entry only);
   - `theming.json` removed, as for a new person: our entries were added
     back next to the foreign one.
5. **Afterwards** (`vm-3-cleanup.log`):
   - test apps removed, plus the portal's background entries for them;
   - the VM back on `e174fc2` (the same system as before) and powered off.
   - The two GTK 3 themes stay installed; the release installs them anyway.

**Not seen:**
- the blocked-folder subtitle in the VM (only in the headless test);
- a Flatpak from another remote;
- the laptop.

## Found on the way

- **M23 Background portal: wrong question for gedit. Fixed in 0.34.0**
  (Kyle: "Fix portal bug first"). gedit's Wayland app id is `gedit`; its
  Flatpak id is `org.gnome.gedit`. The portal matched windows by app id
  only, so it decided gedit had no window and showed "gedit is running in
  the background" while the window was open (`m23-gedit-appid.json`,
  `screens/m25-b.png`). M23's notes had listed this as unseen.
  - **The fix:**
    - gm-core `background.rs`: `app_states_with` counts a window under its
      Wayland app id **and** under the Flatpak id of its process.
      `flatpak_id_from_cgroup` reads the id from the process's scope,
      `app-flatpak-<id>-<n>.scope`; `flatpak_id_from_info` reads it from
      the sandbox's `/.flatpak-info` (`[Application] name=`).
    - gimbal-portal looks each window's pid up in `/proc`. Tests use
      `GIMBAL_PORTAL_PROC` in place of `/proc`.
  - **Tests:** gm-core (both ids, ids with dashes, non-Flatpak scopes); the
    portal's own test now includes a gedit window whose pid is in
    `org.gnome.gedit`'s scope.
  - **VM** (`vm-4-portal-fix.log`, `screens/m25-fix-gedit.png`;
    gimbal-manager `gr1lcf9d…-0.34.0`):
    - gedit's process was in
      `app-flatpak-org.gnome.gedit-3395643086.scope`;
    - `GetAppState` gave `{'org.gnome.gedit': 2, 'gedit': 2}`;
    - no question in 60 s with the window open. Before the fix, the
      question came within seconds.
- **The VM:**
  - QEMU died twice today on the guest restarting its graphics (`systemctl
    restart greetd` and a reboot), with an EGL `epoxy_get_proc_address`
    assertion. Starting it again worked.
  - The VM's session idles into the lock screen during long checks.
    `loginctl unlock-sessions` (root) and `noctalia msg caffeine-enable`
    fix it.

## Released

Dec 8 as v0.34.0 (Kyle: "Release 0.34.0"):
- tag `v0.34.0` at `c1ba5d2` (with M23's portal fix);
- gimbal-nix main=stable=`d665b85` (with `e7804fd`), relocked
  (`m25-logs/relock.log`);
- `deploy-release.log`: the release build is the tested
  `gr1lcf9d…-gimbal-manager-0.34.0`; no failed units; both themes present;
  the override written by the login hook;
- `publish-cache-d665b85.log`: gimbal-manager signed (`gimbal-cache-1`);
- the VM powered off.

Not on the laptop or the ISO yet (UPDATE-QUEUE.md).
