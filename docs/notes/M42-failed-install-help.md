# M42: installers that compile, a failed run you can read, the assistant on it

Brief: `../gimbal-manager-prompts/M42-failed-install-help.md` (Dec 13, 2026,
from Kyle's Hermes report). Built Dec 13 by Claude in one session. The
brief said 0.53.0; that went out with AI4b, so this is for **0.54.0**.
Kyle's three questions were left at their defaults: build tools in the
sandbox only, "Add software for this run" allowed, separate log files.

## What was wrong

Hermes's desktop app compiles the Node module node-pty (no prebuilt file
for Node 26). The Store's sandbox inherits the desktop's PATH, which has no
gcc, g++, make or pkg-config, so `node-gyp rebuild` failed, Hermes built
only its terminal parts and exited 1. Its quiet mode printed the last 20
lines of the step ("Preparing pinned cua-driver…"), the real error stayed
in `~/.hermes/logs/install.log` inside the sandbox, and that was deleted.
M36's "the desktop build works" had run `gm-sandbox` from the build shell,
whose PATH has a compiler.

## Part A: build tools in the sandbox

- **A1 (gimbal-nix `c7790f9`, local).** `packages/sandbox-tools.nix`: one
  `buildEnv` of gcc (C and C++), gnumake, pkg-config, python3 and binutils,
  `bin` only. `apps.nix` puts it at `/etc/gimbal/sandbox-tools` on installed
  systems (`!gimbal.live`: not on the USB stick); `nix build .#sandbox-tools`
  builds it alone. Closure **554 MiB**; **581 MB** of it isn't on Kyle's
  desktop yet. Not on the desktop's PATH.
- **A2.** `gm-system::sandbox::build_tools()` follows
  `/etc/gimbal/sandbox-tools/bin` into the Nix store (or
  `GIMBAL_SANDBOX_TOOLS`, for tests) and `sandbox_path()` puts it after the
  computer's own folders, then a run's extra folders (C3). Every run has it.
  Before gimbal-nix has A1, nothing changes.
- **A4.** `tests/install-scripts/vm-run.py` runs gm-sandbox with the Store's
  PATH (the system's programs and bubblewrap), stops if a compiler is on it,
  stops if `/etc/gimbal/sandbox-tools/bin` lacks gcc, g++ or make, and
  writes `environment.json`. README updated. Not run in the VM this time.

## Part B: a failed run you can read

- **B1.** `gm-core::failed_run::pick`: `*.log` files under the sandbox home
  written since the run started (not under `node_modules`), the newest 5,
  2 MB together shared so a big file can't crowd out a small one, the end of
  each when cut. `gm-system::sandbox::keep_logs` copies them, home written as
  `~`, into a folder named like the saved log:
  `~/.local/state/gimbal-manager/sandbox/<app>-<time>/` beside
  `<app>-<time>.log`, flat names (`.hermes/logs/install.log` →
  `hermes-logs-install.log`), each starting "From ~/…". Separate files, as
  question 3's default.
- **B2.** `failed_run::error_line`: in the kept logs first, then what the
  run printed; node-gyp's `gyp ERR! stack Error:` / `gyp ERR! find` first,
  then lines starting `fatal:`, `error:`, `Error:`, `ERROR:`, `ERR_`,
  `error[`, or with `ERR_PNPM_`, `npm error `, `gyp ERR!`, then lines with
  ` failed` (not "0 failed"); colours stripped, 240 characters. The dialog
  shows "The step that failed said:" and the line (`failed-line`) above
  everything else.
- **B3.** The body lists Gimbal's log and every kept file ("The
  installer's own log is saved in …").

## Part C: the assistant on a failed run

- **C1.** With `install-scripts` allowed: **Ask the assistant**
  (`agent-ask-failed-run`), the provider's privacy line (`agent-privacy`), a
  status line and one action button (`agent-failure-action`), hidden until
  an answer. Off: none of it (the failed-run test walks the dialog with
  `assert_vanilla`).
- **C2.** `assistant::failure_message`: the command, how it ended, the
  error line, up to 200 lines around it (`failed_run::context`, ¾ before)
  with `~` for the home, cut to 40 KB, the app's other ways (Hermes:
  Terminal only, from `starter_apps`), and the build tools when present.
  Nothing else from the home.
- **C3.** `failure_task()` (schema: cause, action
  `try_variant|add_packages|nothing`, variant, packages, help_link) through
  the existing `ask_value`, any provider. `failure_answer` holds it to what
  Gimbal offered: a variant only if it's one of the listed labels, packages
  only plain attribute names (six at most, `pkgs.`/`nixpkgs#` stripped),
  a help link only https and only if it's in the log sent; the cause cut to
  two sentences. The UI then checks each package with the same nixpkgs
  lookup P6c3 uses and drops what's missing, unfree or broken (and says
  so). No commands, no root.
- **C4.** One button: *Try "Terminal only"* starts that way's run;
  *Try again with cmake…* fetches each package with `nix build --no-link`
  (`gm-system::assistant::package_bins`, the store only) and starts the
  same command with their `bin` folders after the build tools
  (`sandbox_ui::start_with`, `Work::extra_path`, Nix store paths only).
  Either way it's a new run, reviewed as usual.
- **C5.** The Settings line: "Suggests what to do with install-script lines
  Gimbal can't translate, and why an installer failed. Sends those lines or
  the end of its log. Gimbal checks every suggestion, and you choose."
- **C6.** Tests use the stand-in (`assistant-fake/failure.json`,
  `known.json`, `bins.json`). No real model was called.

## Checks

- `scripts/check.sh` passed (Dec 13): fmt, clippy `-D warnings`, the
  tests on a private headless Mango (gm-core 456, gm-system 73 + 1 ignored,
  gm-ui 258, the rest as before), the release build, `cargo
  deny`. No `gtk4-broadwayd` or test Mango left.
- New tests: gm-core `failed_run` (7: which logs, the shares, names, `~`,
  Hermes's real `gyp ERR! stack` line, other installers' errors, the
  context) and `assistant` (the message, held answers); gm-system
  `build_tools_come_after_the_computers_own_programs`,
  `a_failed_runs_own_logs_are_kept_with_the_home_as_a_tilde`; gm-ui
  `a_failed_run_keeps_its_installers_log_and_names_the_failed_line` (AI off,
  `assert_vanilla` on the dialog), `the_saved_files_are_listed`,
  `the_assistant_on_a_failed_run_offers_another_way` (Hermes Desktop →
  Terminal only, the request has the line and no home path),
  `the_assistant_can_add_only_checked_software_to_a_new_run` (cmake kept,
  an unfree and an unknown package dropped and named, a link not in the log
  dropped, the new run's PATH has cmake's folder; "nothing" shows no
  button).
- **Step 2, the real Hermes v1.0.3 (`HERMES_DESKTOP`), on Kyle's desktop
  in scratch roots (`/tmp/gimbal-m42-*`, as M36), gm-sandbox started with
  `env -i` and the desktop's PATH plus bubblewrap only (no gcc, g++, cc,
  make, pkg-config):**
  - without the build tools: **Failed(1)** in 191 s; kept
    `kept-logs/hermes-logs-install.log` (from `~/.hermes/logs/install.log`,
    no home path in it); "the step that failed said:
    `.../node-pty@1.1.0/node_modules/node-pty install: gyp ERR! stack
    Error: not found: make`".
  - with `GIMBAL_SANDBOX_TOOLS` = gimbal-nix's `.#sandbox-tools`
    (`/nix/store/0rkxkjci…-gimbal-sandbox-tools/bin`, the same path the VM
    configuration evaluates to): **Finished** in 312 s, then again with
    `--install` (303 s): "Desktop packaged app ready".
- **Step 4 (A3):** the installed app's `pty.node` was built by Nix's GCC
  16.2.0, RUNPATH Nix's glibc 2.44 and gcc-lib. `hermes desktop
  --skip-build` with the scratch home on a private headless Mango (own
  `XDG_RUNTIME_DIR`, no D-Bus): Hermes's **"Set up your agent"** over
  Chats, v1.0.3, after 20 s
  (`../gimbal-manager-prompts/m42-logs/hermes-desktop-first-run.png`;
  the red bar at the top is the test Mango config's `drag_tile_small`, a
  key `~/mango/build-local` doesn't know, not Hermes). Logs of both runs in
  `m42-logs/`. Hermes's gateway, which the desktop app starts itself,
  started once more as the app was stopped; stopped by PID; no user unit,
  nothing left with the scratch home; scratch folders deleted.
- **Step 3 (live UI):** covered by the gm-ui tests above, which run the
  real dialogs on a private headless Mango with the stand-in installer and
  assistant. Pictures of the dialog weren't taken: the test windows aren't
  drawn on that display (`WidgetPaintable` gave nothing).
- gimbal-nix: `nix eval` of `gimbal-vm`'s
  `environment.etc."gimbal/sandbox-tools".source` gives the tested path;
  the installer ISO's configuration has no such entry.

## Worth knowing

- Programs compiled in the sandbox point at the Nix store's glibc and
  libstdc++ (RUNPATH). The build tools keep those paths alive while this
  Gimbal OS has them; after a later update collects old paths, Electron
  apps started through nix-ld still find libstdc++ through nix-ld's
  libraries, but a reinstall from the Store is the clean fix if one stops
  starting.
- `looked_for` showed "Whether (~/.hermes/tools/…/index.js:77:9) is
  installed" from node-gyp's stack trace: an old, harmless parse of
  `which` errors (not M42).

## Released (Dec 13, 2026)

Kyle: "Release M42", then "Release M42 and M43 together". **0.54.0**: tag
`v0.54.0` at `e59cdfc` (M42 `66b2cd4`, version `1394421`, M43 `e59cdfc`).
`scripts/check.sh` passed on `e59cdfc` (an earlier run on `1394421` had
failed `searching_opens_the_page_at_the_setting` while the M43 session's
uncommitted work and tests shared the tree and the machine; that test
passed 3 of 3 alone). gimbal-nix main=stable=`ef092aa` (input bump and
CHANGELOG on `c7790f9` and M43's `05a9f3b`). Kyle's system built without
switching: `gimbal-manager-0.54.0`, `/etc/gimbal/sandbox-tools` →
`0rkxkjci…-gimbal-sandbox-tools`, no gcc on the system's PATH. Cache
gimbal-cache `4411387`, 14 paths, verified.

## What Kyle checks after `gimbal update`

1. Store → Hermes Agent → **Desktop app** → Install: the run finishes
   (about 5 minutes), the review offers it, and Hermes Agent opens from
   the apps menu.
2. If any installer fails: the "didn't finish" window shows "The step that
   failed said:" and names the saved logs; with Help with install scripts
   on, **Ask the assistant** answers with one button or none.

Not checked on the laptop; not run through the VM test set; no real model
was asked (needs Kyle's yes).
