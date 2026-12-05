# P5e: system updates through gimbald, prepared in the background

Built by Claude, Dec 5, 2026 (Kyle: "You can build P5e"). Brief:
`../gimbal-manager-prompts/P5e-system-updates.md` (S1–S9; S4, S6 and S8
decided by Kyle). Kyle renamed the tabs: the Apps tab is now **Store** and
the brief's Updates tab is **Library**. Evidence is in
`../gimbal-nix-prompts/p5e-logs/`. Released as v0.6.0 (`6550ed2`, Kyle:
"Release 0.6.0") with gimbal-nix main = stable = `807e6c4`; the package
cache was refreshed (`publish-cache-807e6c4.log`).

## What changed for the user

- **Three tabs:** Settings, **Store** and **Library** (S4).
  - **Store** finds and installs: search, Browse, and "Install from a file or
    a command" ("Install a .deb…", "Install an AppImage…", "Install from a
    command…"). A line under it says "Your installed apps and updates are in
    Library."
  - **Library** holds everything installed:
    - **Gimbal OS** at the top: "Gimbal OS REV (DATE)", then "This is the
      latest version" or "A newer version is available: REV.";
      - "Ready to install: prepared last night." when the night's prepare
        built it, else "It will be downloaded and built during the update.
        That can take a while; the computer stays usable.";
      - **Update now**, through the same progress dialog as installs;
      - the kernel guard's message with **Keep my current kernel and
        update**;
      - a failed import found by the prepare (S7): "Zoom Workplace doesn't
        build with this update yet. Updating anyway will try it in
        compatibility mode.", with the log line under Details;
      - **Advanced → Apply my changes**, for hand edits to `custom.nix` and
        `configuration.nix`.
    - **Installed apps:** the one-row-per-app list moved here unchanged
      (every kind), **apps with an update first**, then A–Z. Each row keeps
      Update and Remove. **Check for updates** checks Gimbal OS too.
      **Update all** (from two updates) updates every app that has one, one
      after the other, stopping at the first that fails. A row opens the
      app's page in the Library's own pages.
    - "Installed by command" and "Found in your home folder" below it.
  - **The Library tab's badge** shows how many updates are waiting (apps,
    and 1 for Gimbal OS).
- **`gimbal update` and `gimbal apply`** go through gimbald now
  (`gimbal-client`), so no more sudo in `gimbal`, and an update and an
  install can never rebuild at the same time. Polkit asks for the password
  (S8: every time, with polkit's short `auth_admin_keep`).
  - `gimbal update` stops at the kernel guard with exit status 3 and says
    to run `gimbal update --keep-kernel` to keep the running kernel.
  - `gimbal status` adds the prepared update's line.
  - A failed update puts `flake.lock` and `kernel-skip.json` back.
- **The nightly prepare (S5):** `gimbal-prepare.timer` (root) at 02:00,
  `Persistent`, on AC only. It builds the next system in the background
  (`nice 19`, idle I/O, `--max-jobs 1 --cores 2`) when `stable` has a newer
  commit, the computer isn't metered and 10 GB are free. Anything the user
  starts stops it, and it tries again the next night. Update now then
  builds nothing that was prepared.
- **The weekly notification (S6):** Saturday 06:00, once a week, when
  something is waiting: "Updates are ready: Gimbal OS and 2 apps." with
  **Open Library**. It's critical and never expires, so it stays until
  it's dismissed. If the computer was off or asleep at 06:00, it comes with
  the first hourly run after, while the session is in use. P5d's weekly
  check is due from Saturday 01:00, so its results are fresh by 06:00.

## How it's built

- **gm-core `sysupdate`:**
  - the installed `flake.lock` (`parse_lock`: the `gimbal` input's rev,
    date, where it comes from and its nixpkgs);
  - the kernel guard: `kernel_to_build` reads `linux-<version>.drv` from
    the "will be built" list of `nix build --dry-run`, and
    `kernel_message` / `keep_kernel_json`;
  - `nix_error`: the cause of a failed Nix command, for messages;
  - the prepare's record (`Prepared`), `failed_builds` / `failed_app`;
  - `notify_due` and `ready_text` for S6.
  - `deb_update::weekly_go` is due from the week's Saturday 01:00
    (`Moment.week_start`).
- **gimbald:**
  - `Update(b keep_kernel)` and `Prepare()`, behind the new polkit action
    `io.github.kcanady21.gimbal.update` (`auth_admin_keep`);
  - all jobs share the one job lock. A call that arrives while a prepare
    runs cancels it (the build is stopped by its PID) and waits for it to
    finish first;
  - `update.rs`: the update (lock and kernel-skip kept and put back), the
    guard, and the prepare with its conditions and `state.json`;
  - `git` and `ionice` are on its unit's path.
- **gm-system:** `Client::update` and `Client::prepare`, and the
  `gimbal-client` program (`update [--keep-kernel] | apply | prepare`),
  installed beside gimbald.
- **gm-ui:**
  - `library_page.rs`: the Gimbal OS group, read as the user from the
    installed `flake.lock`, `git ls-remote` of the followed branch (as
    `gimbal status` does; no root needed and nothing new in gimbald), and
    `/var/lib/gimbal/prepared/state.json`;
  - `apps_page.rs`: the list, its buttons and the home-folder groups are
    placed in the Library page (moved, not copied), "Update all" for every
    kind, updates first, the badge, and `Job::SystemUpdate` /
    `Job::Apply`;
  - app pages open in the tab they were opened from (`app_page::open_in`);
  - `weekly.rs`: `--notify-updates`. "Open Library" starts Gimbal Manager
    with `systemd-run --user`, so it outlives the notify run;
  - `main.rs`: `--library` (and `--updates`) opens the Library tab, through
    the `app.library` action when Gimbal Manager is already open.
- **gimbal-nix:**
  - `gimbal-command.sh`: `update`, `apply` call `gimbal-client`; `status`
    reads the prepared record; `snapshots` is unchanged;
  - `gimbal-command.nix`: `gimbal-prepare.service` and `.timer`;
  - `desktop/update-check.nix`: `gimbal-update-notify.service` and its
    hourly timer (no AC condition; `TimeoutStartSec=infinity`, as it waits
    for the notification's answer). Both weekly user units get `git`,
    `gzip`, `dpkg` and `flatpak` on their PATH.

## Checks

- **[observed] `scripts/check.sh` passes** (`check.log`):
  - gm-core 104, gm-system 25;
  - gimbald 27 session tests (6 new) and 1 unit test;
  - UI 57 headless (6 new), plus the Saturday arithmetic;
  - the release build, and `cargo deny`.
- **The new tests:**
  - **gimbald:** an update that moves the lock; the kernel guard, then
    keep; a failed switch puts the lock and `kernel-skip.json` back; a
    prepare, then an update that uses it; a prepare that records a kernel,
    a failed import and "not now"; a prepare that steps aside for an Apply.
  - **gm-core:** the lock parser, the dry-run parser, `kernel-skip.json`,
    the kernel message (also the same-version case), the Nix error's
    gist, `notify_due`, `ready_text`, and the weekly run due from
    Saturday 01:00.
  - **UI:**
    - the tabs: Settings, Store, Library;
    - the Store without the list and with the pointer line;
    - updates first, the badge's count, "Update all" for two kinds of
      update in turn, and a row opening its page in the Library;
    - Gimbal OS latest, newer, prepared, a failed import, and the kernel
      guard from an update and from a prepare;
    - Update now, Keep my current kernel and update, and Apply.
  - The installed-list tests run unchanged against the list's new place.
- **[observed] The build VM, for real** (installed-style: `/etc/nixos`
  written as the installer writes it, following `stable` of a local
  repository, `git+file:///root/gn-src`, VM-only;
  `setup-installed-style*.log`):
  - **Installed:** `gimbal-client`, the polkit action, the root
    `gimbal-prepare.timer` (02:00) and the user `gimbal-update-notify.timer`.
    shellcheck caught a variable left in `gimbal-command.sh`; it's removed.
  - **An imported `.deb`** (Minecraft Launcher 2.1.3) through gimbald
    (`import-deb.log`). A new commit (B) changes how every imported `.deb`
    is built, so the prepare rebuilt it.
  - **The prepare steps aside** (`prepare-cancelled-3.log`): it was
    building Gimbal Manager at nice 19 when an Apply arrived from root.
    The Apply finished in 4.8 s, the prepare said "Stopped: someone needed
    Gimbal. It prepares again tomorrow night.", and no build process was
    left. The next prepare finished it in 1.5 min.
  - **A prepared update is quick** (`update-prepared.log`): `gimbal
    update` took 10.6 s and built nothing. The update before it, not
    prepared, took 1 min 13 s (`update-to-h.log`). The prepared system's
    root was removed after the switch.
  - **As a user without a polkit agent:** "gimbal: Not allowed: the
    password wasn't given, or this account can't change the system."
  - **The kernel guard** (`kernel-guard-2.log`), with a VM-only commit
    that patches the kernel, so cache.nixos.org can't have it:
    - `gimbal update` stopped in 8 s with exit status 3, the guard's
      message and the hint for `--keep-kernel`. `flake.lock` and
      `kernel-skip.json` were unchanged;
    - `--keep-kernel` said "Even keeping Linux 7.3.6, this update needs
      Linux 7.3.6…" (the stand-in patches the kept kernel too), and nothing
      changed;
    - the prepare recorded the kernel without building it, and `gimbal
      status` showed it;
    - **found on the way:** the stand-in kernel has the running kernel's
      version, and the message read as a contradiction. The same-version
      case now says "a new build of Linux 7.3.6 … keep the build you have".
      A misspelt option first showed that an evaluation error is handled
      too (lock back, nothing changed), but the message showed only the
      error's last line; it now shows the error's cause, and the whole
      error goes to the job's log.
  - **The Library tab** (Broadway, as root, so no password; `screens/`):
    - the Store's install buttons and pointer line (1);
    - "A newer version is available", the kernel found by the prepare with
      **Keep my current kernel and update**, the imported `.deb`, and the
      badge (2). Keep ran the update and showed gimbald's message (3, 4);
    - after a real prepare: "Ready to install: prepared last night." (5);
      **Update now** (6) finished with the toast "Gimbal OS is updated from
      1f61e51 to 2536f17 (Dec 05 2026).", "This is the latest version." and
      no badge (7). gimbald's job log shows nothing built;
    - Advanced → **Apply my changes** (9, 10).
    - **Fixed from what the screens showed:** the version row's icon wasn't
      in the theme (`computer-symbolic` now, 8); the guard's red style
      coloured its button (a warning icon now); "It will be downloaded and
      built during the update" showed beside the guard; a system update's
      result was also written as a note in the apps list.
  - **The weekly notification** (`notification-2.log`, `open-library.log`),
    through its real user unit, against a stand-in notification server on
    kyle's session bus (Noctalia needs a desktop session):
    - with nothing waiting: "nothing is waiting; no notification";
    - with a newer Gimbal OS: `Notify` got summary "Updates are ready:
      Gimbal OS.", actions `default` and `open-library` ("Open Library"),
      hints `urgency` 2 and `desktop-entry`, and expiry 0. The unit waited
      for the answer;
    - a second run the same week: "no notification due";
    - dismissed: "notification closed", and the unit ended;
    - **Open Library** with Gimbal Manager already open (Broadway, as kyle,
      on the Settings tab): the open window switched to the Library tab
      (12).
    - **Found and fixed on the way:**
      - user units get NixOS's minimal PATH, so the notify run had no `git`.
        P5d's weekly check unit had no `gzip`, `dpkg-deb` or `flatpak`
        either; P5d's run was only ever started by hand. Both units now list
        them (`desktop/update-check.nix`);
      - the window "Open Library" started was a child of the notify unit,
        which systemd stops when the run ends. It's started with
        `systemd-run --user` now. When Gimbal Manager is already open, its
        `app.library` action shows the tab there.
  - **The build VM is back** on its normal config (`deploy-restore.log`).
    Its config comes from gimbal-nix's working tree, which now expects
    Gimbal Manager 0.6.0 (`gimbal-client`, `--notify-updates`), so until
    the input bump the VM's `gimbal` command and the new units don't work.
    That's why the gimbal-nix commit ships with the 0.6.0 bump (S9).
  - **VM-only workarounds, never in a commit:** the stand-in repository
    under `/root` was made readable for kyle's `git ls-remote` (a switch
    resets `/root` to 0700); kyle's `safe.directory` entry was removed
    afterwards.

## Not done, or different from the brief

- **"About N minutes"** for an update that isn't prepared: there's no
  honest estimate to give, so it says the update "can take a while".
- **The newer version's date** isn't shown, only its commit: `git
  ls-remote` gives the commit alone.
- **The Noctalia check (S6)** needs a desktop session, so it's the laptop
  check below. The notification uses only the freedesktop spec's own hints
  (urgency critical, expiry 0, actions), and nothing of Noctalia's was
  changed. Noctalia 5.6.0's settings mention persistent critical toasts.
- **`checks.gimbald`** (the NixOS VM test) wasn't extended with `Update`;
  the session tests and the real build-VM run cover it.
- **The brief's `status` in gimbal-client** isn't there: `gimbal status`
  reads the lock, the branch and the prepared record itself, with no root.
- **"Keep my current kernel" succeeding** wasn't seen for real: no
  nixpkgs bump with an uncached kernel existed, and the VM's stand-in
  patches the kept kernel too. The session tests cover it (the guard, then
  keep, then the update).
- **`nix flake check` for gimbal-nix** wasn't run in full. The
  installed-style system and `gimbal-vm` were built and switched to, which
  evaluates and builds every module this touches.

## Real hardware (Kyle, on the laptop)

1. The Library tab: Gimbal OS and every installed app in one place. Then
   Update now, noting what the password prompt asks.
2. The next morning, after a night on AC: "Ready to install: prepared last
   night", and an update that's quick.
3. Saturday morning: one notification that stays until it's dismissed, and
   "Open Library" opens the tab.
4. The first update to 0.6.0 still runs through the old `gimbal update`
   (S9).
