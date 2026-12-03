# P1: gimbald (Dec 3)

Built by Claude ("Go ahead and build gimbald"). Scope:
`../gimbal-manager-prompts/SCOPE-APPS.md` (A1–A9, P1); architecture section 4.

## What it is

- **Service:** `crates/gimbald`, a D-Bus system service `io.github.kcanady21.Gimbal1` at `/io/github/kcanady21/Gimbal1`. It runs as root and is started by D-Bus activation through `gimbald.service`.
- **Methods:**
  - `InstallDeb(h, s url)`
  - `Remove(s id)`
  - `Apply()`

  Each returns a job number once polkit agreed and the job took the lock.
- **Signals:** `Progress(u, d, s)`, `Log(u, s)`, `Finished(u, b, s)`.
- **Property:** `Busy`.
- **Permission:** polkit `CheckAuthorization` on the caller's bus name, with user interaction allowed.
  - Actions `io.github.kcanady21.gimbal.manage-apps` and `.apply`, both `auth_admin_keep` for an active session.
  - Root is allowed by polkit itself.
- **InstallDeb:**
  1. The `.deb` arrives as a file descriptor and is copied (4 GiB cap) to `/var/lib/gimbal/incoming`.
  2. `dpkg-deb --field` → `gm_core::deb::parse_control` + `check` (package name, version, amd64/all).
  3. `sha256sum`.
  4. It's renamed to `<package>_<version>_<arch>.deb` (store-safe), then `nix-store --add-fixed sha256`.
  5. GC root `/nix/var/nix/gcroots/gimbal/<id>` (`nix-store --realise --add-root`).
  6. `apps.json` beside `configuration.nix` is written via a temporary file and rename, mode 0644 (schema 1, `gm_core::apps`).
  7. `nixos-rebuild switch --flake /etc/nixos#gimbal`, with every line sent as `Log` and written to `/var/lib/gimbal/logs/job-N.log`.
  8. A failure is retried with `mode = fhs`.
  9. A second failure puts back the old `apps.json` text (or removes it) and the old GC root.
- **Remove** works the same way, dropping the GC root only after a good rebuild.
- **Apply** only rebuilds.
- **Clients:** `crates/gm-system` (`Client::system()` / `Client::on(bus)`, `install_deb`, `remove`, `apply`, `busy`, `installed(dir)`). Its `examples/gm-apps` is a terminal driver.
- **gm-core:** `apps.rs` (`apps.json`) and `deb.rs` (control parsing, checks, the store file name).
- **NixOS:** `nix/gimbald.nix` (`nixosModules.default`, `services.gimbald.enable`):
  - D-Bus policy and activation file through `services.dbus.packages`;
  - polkit actions through `systemPackages`;
  - `restartIfChanged = false`, so a switch doesn't kill gimbald mid-job;
  - `KillMode=process`;
  - `PATH` with `nixos-rebuild`, Nix, `dpkg`, coreutils and git.
- **Not yet:** `apps.json` isn't read by gimbal-nix yet (P2), so a real install can't succeed until P2 is in.

## Checks

**[observed]** `scripts/check.sh` passes:
- fmt and clippy;
- 35 tests: gm-core 19, gm-network 2, gm-system 1, gimbald 6, UI 7;
- the release build;
- deny.

**[observed]** gimbald's session tests (`crates/gimbald/tests/session.rs`) run the real binary with `--test-session` on a private `dbus-daemon` that the test starts and kills by PID. They use `tests/fixtures`' fake `nix-store` and `nixos-rebuild`, and real `.deb` files built with `dpkg-deb`:
- **install:** `apps.json` entry, store copy, GC root, Progress and Log events, incoming folder cleaned, log kept;
- **patch failure:** retried as FHS (two rebuilds), `mode: fhs`;
- **broken package:** `apps.json` byte-for-byte as before, no GC root;
- **remove:** entry and root gone; a second remove says "isn't installed";
- **junk file and an arm64 `.deb`:** refused in plain words, nothing written, no rebuild;
- **one job at a time:** a second call during a slow job gets "Gimbal is already making a change…".

**[observed]** The NixOS VM test (`checks.x86_64-linux.gimbald`, built in the build VM against gimbal-nix's nixpkgs 8ce6465) passes:
- gimbald isn't running before the first call;
- root's `gm-apps install` activates it, polkit allows it, and the real `nix-store` adds the `.deb`;
- the rebuild fails (no flake in the test machine), is retried in compatibility mode, then rolls back: no `apps.json`, no GC root, incoming empty;
- user `ada` with no polkit agent gets "Not allowed…" for install and apply, and no job starts;
- `pkaction` lists both actions.

A first run failed only on the test's own `ls | grep -q` (SIGPIPE); fixed.

## Notes for later parts

- **P2** needs `mkInstalledSystem` to read `apps.json` next to `configuration.nix`, and `requireFile`-style references by `file` + `sha256`. The store copy is already there under that name, kept by the GC root.
- **Errors:** `Remove` of an unknown id finishes with ok=false (a job ran), while polkit and busy refusals are D-Bus errors (no job). The Apps tab handles both.
- **No updates yet.** A newer `.deb` of the same package replaces the entry (`upsert`); the old store copy loses its root and is collected later.
