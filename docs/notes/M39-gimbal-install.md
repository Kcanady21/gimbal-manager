# M39: `gimbal install NAME` from the terminal

Built by Claude, Dec 11, 2026 (Kyle: "100% agree. Add gimbal try to the
brief, then build M39"). The brief is
`../gimbal-manager-prompts/M39-gimbal-install-command.md`.

Version: Gimbal Manager 0.47.0, RELEASED Dec 11 (Kyle: "Release M39"): tag
`v0.47.0` at `618732f` ("Release 0.47.0" on top of `ed87129`). check.sh on
the release commit: the first run failed only the known search-scroll flake
(214/215 UI), the second run passed everything. gimbal-nix
main=stable=`29e080a` (input bump + CHANGELOG 0.47.0 + "Gimbal OS e28e923."
under 0.46.1, on top of `a069f12`, the `gimbal` command). Kyle's whole
system built with it (`gimbal-manager-0.47.0`; the built system's own
`gimbal search ripgrep` answered). Package cache gimbal-cache `342fd51` (14
paths, verified ~90 s after the push).

## Why

A terminal user had no good way to install anything. There's no apt.
`nix profile install` works, but Gimbal never sees what it installs: the
Library doesn't list it, updates skip it, and it's outside D13. Editing
configuration.nix and running `gimbal apply` works, but it's a lot to ask
for `htop`. Kyle's aim (Dec 11): it should *feel* like `nix profile
install` (one command, no config editing) and *do* what editing the system
config does (it goes into Gimbal's config through apps.json, survives
rebuilds, shows in the Library and rolls back with History). The scope is
every NixOS package (24,563 on Dec 11: uv, ruff, gh, bun…), not only the
Store's desktop apps.

## What was built

- **gm-core `terminal`** (no I/O): the arguments; finding NAME (recipe id,
  then attribute, then a needs-setup package, then any NixOS package, then
  Flatpak id (any case), then app name, then the welcome's own apps, then a
  package's `mainProgram`, so `rg` finds ripgrep); the kind, from the app
  page's own `page::build` (D13, the first row with Install; never a second
  copy of the order); and every line and the `--json` items.
  `search::by_program` is new, and `page::instead_of` moved out of the app
  page so the Store and the terminal share it.
- **gm-system `terminal`** (no GTK): runs it against the Store's index
  files, Flathub's catalog, apps.json, Flatpak, gimbald and `nix shell`.
  Gimbald calls are the Store's (`InstallNixpkgs`, `InstallRecipe`,
  `InstallDeb`, `InstallAppImage`, `Remove`), so polkit asks for the
  password exactly as it does from the Store. Flatpaks go to the system
  installation with the Store's ref and branch.
- **gimbal-manager `--apps …`**: handled in `main()` before GTK, like
  `--exit-node`. It isn't a separate binary, because the wrapper already puts
  dpkg-deb, unsquashfs and curl on PATH. `--install-command TEXT` and
  `--welcome-app ID` are new window flags (with `app.install-command`) for
  what only the window can do.
- **gimbal-nix `gimbal-command.sh`**: `install|remove|search|list|try` →
  `exec gimbal-manager --apps "$@"`, plus help lines.

What the person sees:

- `gimbal install NAME` prints what NAME is ("code: Fast, effective… coding
  CLI"). If other packages run as that name, it says so ("Also run as
  “code”: vscode…"). It also says which kind it picked when there are two
  ("…Installing the NixOS package (add --flatpak for the other)"), whether
  the kind isn't open source, and that it means a rebuild. Then it asks
  `[Y/n]`. `-y` says yes. With no terminal and no `-y` it asks nothing and
  says to run again with `--yes`.
- Several apps with the same name: a numbered list, with a number asked at
  a terminal. With `-y`, or without a terminal, it never guesses: exit 1.
- Files and links: a `.deb` or AppImage gets the Store's Import checks: the
  NixOS version offered first (A10), a recipe that provides the package
  (F2), a file that only adds an apt source (F1). A link downloads with curl
  to `~/.cache/gimbal-manager/downloads/` first. A `.sh` link opens the
  Store's Install from a command with `curl -fsSL URL | sh` filled in. With
  no desktop it prints the command to paste.
- `remove NAME` finds an installed app by id, name or program. A program
  Gimbal didn't install gets one line on where it came from (`nix
  profile`, your own packages list, Gimbal OS itself, a folder in home) and
  how to remove it.
- `try NAME` starts `$SHELL` inside `nix shell nixpkgs#ATTR` with
  `GIMBAL_TRY=ATTR`. `try NAME -- ARGS` runs the `mainProgram` once with
  ARGS and exits with its status. `nixpkgs` is the system's own flake
  registry entry (NixOS sets it on flake systems). Here it is the same rev
  as the package list (4d32be5), so nothing but the package downloads.
  Unfree packages get `--impure` and `NIXPKGS_ALLOW_UNFREE=1`.
- Self-updating tools (uv, rustup, bun, deno, yt-dlp): after the install,
  one line says their own self-update won't work and Gimbal keeps them up
  to date.
- Exit statuses: 0 done or already there, 1 not found, refused or several,
  2 the install failed. On a failure the last 15 log lines are shown;
  `-v` shows the whole log as it comes.

Nothing in this is agentic (D16): no assistant text, nothing in
`agents::FUNCTIONS`.

## How it was checked

- `cargo test -p gm-core --lib terminal`: 15 tests (arguments, file kinds,
  identifiers before names, several by program, the Store's choice,
  not-open-source and self-updating lines, search/list lines and JSON field
  names, exact names first, where other programs come from, try).
- `cargo test -p gimbald --test session terminal`: a test gimbald on a
  private bus, with the Flatpak stand-in and two Flatpaks both called Notes.
  It covers: install localsend `-y` (recorded in apps.json); again → already
  installed; unrar without `-y` → asked, not done; unrar answering "n" →
  not done; "Notes" `-y` → the list, exit 1; "notes" answering "2" and
  Enter → org.other.Notes installed by Flatpak; org.example.Notes by id; a
  real `.deb` and AppImage `-y`; list; `search --json`; steam → needs setup;
  unknown names; remove by id (NixOS, .deb, AppImage, Flatpak); "remove
  notes" with two installed → refused.
- On this desktop, read-only, with scratch XDG dirs and no display:
  - `search uv`: uv first ("uv (NixOS 0.13.10, installed) — …").
  - `install uv`: "uv is already installed (the NixOS package)" (it is, in
    /etc/nixos/apps.json).
  - `install rg`: "“rg” is the program in ripgrep", then the question.
  - `install code`: the other `code` and "Also run as “code”: vscode…".
  - `install gimp`: NixOS chosen, Flatpak offered.
  - `install hermes`: the welcome's list.
  - `install steam`: already set up.
  - `install https://astral.sh/uv/install.sh`, with no desktop: the command
    to paste.
  - `remove git`: "part of Gimbal OS…".
  - `list`: the Library's 26 apps.
  - Each install stopped at the question; nothing was installed.
- `gimbal try cowsay -- hello from gimbal try` on this desktop: 14 KiB
  fetched from cache.nixos.org, the cow printed, exit 0, and `cowsay` not on
  PATH afterwards. `try steam` → "needs system setup…".
- `gimbal-command.sh`: shellcheck clean. Arguments with spaces reach
  `gimbal-manager --apps` untouched (checked with a stand-in).
- `scripts/check.sh`: all checks passed (fmt, clippy `-D warnings`, gm-core
  411, gimbald session 65, UI 215 on a private headless Mango, release build,
  `cargo deny`). The first run had 4 UI failures in Default apps and
  Settings search, none of them in code M39 touches. Run alone, three passed
  at once. The known search-scroll flake (`searching_opens_the_page_at_the_setting`)
  passed 4 out of 4 on both this tree and an untouched copy of `bf6716a`.

## Not done here / for Kyle

- **A real install from a terminal on this desktop was not run.** It would
  change the system, and the interactive check was blocked for that reason.
  After the update: `gimbal install btop` (polkit asks: fingerprint
  first), then Library shows btop. Then `gimbal remove btop`. Also `gimbal
  try uv`, then `exit`.
- Polkit from SSH or a text console: the same as `gimbal update`
  (gimbal-client). With no polkit agent, gimbald's check fails. No
  `pkttyagent` was added, to keep both the same.
- Ctrl+C during a gimbald job ends the command, not the job. A line says
  so before the job starts. glib's signal source is in the `glib-unix`
  crate, which this workspace doesn't use.
- `try`'s shell inherits Gimbal Manager's GTK wrapper variables
  (`XDG_DATA_DIRS`, `GIO_EXTRA_MODULES` prefixes). They're harmless for
  terminal use.
- `search` lists apps by the Store's own substring ranking, so short words
  bring unrelated Flathub apps after the exact match. That's the Store's
  ranking, left as it is.
- Out of scope, as the brief says: pip/npm/cargo, running install scripts
  in the terminal, an `apt` alias.
