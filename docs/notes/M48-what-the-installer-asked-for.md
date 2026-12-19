# M48: act on what an installer asked for, not only what it ran

Brief: `gimbal-manager-prompts/M48-what-the-installer-asked-for.md`.
Built Dec 18, 2026 by Claude (Kyle: "Build M48 then M49"), on top of
`bfcb854` (0.68.0). gimbal-nix: `lib/program-packages.nix`, two Debian
names, and the index's `programs` (committed separately in gimbal-nix).
Kyle's three choices weren't answered, so the brief's defaults are used:
needed packages ticked, at most 5 rounds, a real-home folder is only named.

## The gap

Translation (P6c) worked only from what the sandbox recorded a script
*running*: fake `sudo`/`apt` calls and commands that weren't there when run.
A build-from-source installer like PengVIn's checks first (`command -v
glslangValidator`) and stops with an instruction ("Install glslang: sudo
apt install glslang-tools"). Nothing it did was recorded as a need, so with
AI off there was no way forward, and with AI on only a model's guess. And
Gimbal Manager couldn't run PengVIn's command at all: Check needed an
`http(s)` link and `rad clone rad:z2K8…` has none.

## What changed

**gm-core**
- `sandbox.rs`:
  - `checked_tools(trace)`: the programs a script asked about with
    `command -v`, `which`, `hash` or `type`, without basic tools and shell
    builtins.
  - `printed_install_lines(output, ran)`: `apt`/`apt-get`/`aptitude
    install` lines it printed, as `apt-get install <names>`. Options are
    dropped, and a list ends where the printed command ends (a closing
    backtick, comma, full stop) or at a plain word ("use apt install to…"
    gives nothing). Lines it also ran aren't repeated. It also notes another
    Linux's line (dnf, pacman, zypper, yum, apk).
  - `last_lines(output)`: the last three lines, for "It stopped and said".
  - `home_folders_named(looked_for, stopped_with)`: `~/…` folders it named
    (`~/.radicle/keys` → `.radicle`, `~/.config/x/y` → `.config/x`).
  - `wanted_tools(report)`: not found plus missing, without another Linux's
    package tools.
  - `Report` has `not_found`, `asked_lines`, `asked_other_linux`,
    `stopped_with` and `home_needed`, also in `report_json` (gm-sandbox
    `--json`, the test set).
  - `app_name(report, command)` now takes the command: with no link, the
    name comes from `command::name_without_link` (the folder a `git
    clone`/`rad clone` made, else the first program, skipping shell words
    like `command`, `sudo`, `bash`).
- `wanted.rs` (new): `wants(report, index, choices)` turns those into
  packages to try. For a program: the index's `programs` table, then the
  program's own name, then a search. For a printed package: the index's
  nixpkgs names for that Debian package, then the Debian name, then a
  search. A saved choice for the line is used. Library and base packages,
  and lines a recipe covers, aren't wants. `offer` (only new packages, none
  after `MAX_ROUNDS` = 5), `offer_words`, `home_words`.
- `command.rs`: `runs_something` (Check's new rule) and `name_without_link`.
- `nixindex.rs`: `Index::programs`.

**gm-system**
- `sandbox.rs`:
  - `run_path(work, places)` is the run's PATH, used by `argv` and by
    `on_run_path`. `on_run_path` looks a program up after the run, mapping
    the sandbox's own `bin` and fake home to their real folders, and counts
    only what the sandbox shows of the system.
  - `collect` fills `not_found` and `home_needed`. For `home_needed` it
    checks only that the folder exists in the real home and not in the
    sandbox's. It never reads it.
  - `Work` has `extra_packages` and `round`.
- `examples/gm-sandbox.rs`: `--with ATTR` (packages on the run's PATH, as
  "Try again with …" does) and the new fields in its text output.

**gm-ui**
- The "didn't finish" dialog (`show_unfinished`):
  - **It stopped and said:** with its last lines, when M42's error line
    finds nothing.
  - The **home-folder line** (D1).
  - The **offer**: "It looked for … and asked for … to be installed.
    Gimbal OS has them: …" while `resolve_wants` checks each candidate.
    The candidate must exist, be free and not broken (`lookup_check`), and
    for a program its `bin` folders must have that file (`bins_for`, which
    is `package_bins`: `nix build --no-link` as the user). Then the button
    **Try again with A and B** appears. No AI: it shows with AI off, and
    nothing in it mentions AI (D16).
- `Extra { path, packages, round }`: `start_with` takes it. "Try again
  with …" starts round + 1 with this run's additions plus the new ones.
  Plain "Try again"/"Run again" keep the additions (B3). The assistant's
  "Add software for this run" (M42 C3) now also records its package names.
  The run dialog says "Round 2: with A and B from Gimbal OS's software."
- The review: **Needed by the installer**, one ticked row per added
  package. Ticked ones go into the install's `TranslatedApp.packages`, which
  gimbald checks with `nix eval` as for the assistant's picks. A review with
  only needed packages can still be installed.
- The command dialog: Check is enabled for any command that runs something
  (`runs_something`). The sandbox offer says "From a command (no web link),
  so Gimbal can't match it to an installer it knows." when there's no link.
- `AppsPage::last_work`: the last run's record (round, packages), for
  tests.

**gimbal-nix** (separate commit there)
- `lib/program-packages.nix`: 39 program names → attributes (glslangValidator
  → glslang, cargo/rustc → rustup, rad → radicle-node, cc → gcc…). Every
  attribute is checked when the index is built (`apps.nix`
  `programPackages`), so a rename fails the build.
- `lib/deb-programs.nix`: `rustup = [ rustup ]`, `glslang-tools = [ glslang ]`.
- The index (`share/gimbal/nixpkgs-apps.json`) gets `programs`. The built
  index has all 39 names; `glslang-tools` → glslang 16.6.0, `rustup` →
  rustup 1.29.3.

**Test set** (`tests/install-scripts`)
- Two entries: `m48-checks-tools` and `m48-checks-tools-with`, a stand-in
  written into the command itself (no download), shown Ubuntu. Expected:
  `notFound` [glslangValidator] and `askedLines` [apt-get install
  glslang-tools]. The second gets `with` [glslang, rustup] and expects it to
  finish and install `m48-demo`.
- `vm-run.py` passes `with` as `--with`. `check.py` compares `notFound` and
  `askedLines` when an entry expects them (a new `test_check` case).

## Verified

- gm-core: 500 unit tests, including PengVIn's real lines
  (`printed_install_lines`, `checked_tools` over its `for tool in …` loop,
  `wants` for its programs and printed packages, the naming).
- UI tests (private headless Mango): `a_run_that_stops_for_its_tools_is_tried_again_with_them`
  (offer words, the search's first result rejected because it lacks the
  program, round 2's PATH and packages, no new offer, Try again keeps them,
  the review's rows, Install keeps only the ticked one),
  `the_offer_stops_after_five_rounds_and_names_real_home_folders`,
  `a_command_with_no_link_runs_in_the_sandbox_named_after_its_folder`. The
  command dialog's Check test was updated to the new rule.
- The stand-in through the **real sandbox** on the desktop (a local
  script, nothing downloaded), with the new index:

  ```
  === round 1   (gm-sandbox --distro ubuntu "$CMD")
  == Failed(12), shown Ubuntu 24.04
  checked: Whether glslangValidator is installed
  not found: glslangValidator
  asked: apt-get install glslang-tools
  stopped with: Install glslang: sudo apt install glslang-tools
  === round 2   (--with glslang --with rustup --install)
  == Finished, shown Ubuntu 24.04
  command: m48-demo (~/.local/bin/m48-demo)
  installed m48-demo (1 files, 2 folders)
  $ m48-demo  ->  m48-demo 1.0
  ```

- **Live check in the real app** (debug build, real `nix` lookups, scratch
  `XDG_*` dirs, private bus) on a private headless Mango, driven with
  M33's virtual pointer. Broadway aborted with its known
  `reused_node->consumed` assertion as soon as the run dialog opened (twice),
  so the check moved to Mango + grim. The stand-in looked for `cowsay` and
  printed `sudo apt install cowsay`:
  1. `--install-command` with no link: the offer starts "From a command (no
     web link)…" (`m48-logs/1-no-link-offer.png`).
  2. The run stopped: "It stopped and said: Install cowsay: sudo apt install
     cowsay", "It looked for cowsay. Gimbal OS has it: cowsay.", **Try again
     with cowsay** (`2-didnt-finish-offer.png`). The heading said
     "command's installer": fixed afterwards (`name_without_link` skips
     shell words; unit test added).
  3. Round 2 finished. The review lists `m48-live` and **Needed by the
     installer: cowsay**, ticked (`3-round-2-review.png`). Install wasn't
     pressed: it would change this computer.
  Pictures in `gimbal-manager-prompts/m48-logs/`.
- `scripts/check.sh`: see the end of this file.

## Not done / for Kyle

- **The real PengVIn script in the build VM** (brief step 7) wasn't run:
  the VM's drive isn't mounted (`/run/media/kyle` doesn't exist). Expected,
  from reading the script: `rad clone` stops first (no Radicle on the
  sandbox's PATH), offering `radicle-node`. Round 2 then stops on the
  missing Radicle identity, and D1 names `~/.radicle` if the error prints
  that path.
- The new test-set entries run only in the VM (`tests/install-scripts/run.sh`).
- The offer is in the "didn't finish" dialog only. A finished run's review
  doesn't offer programs it looked for, because installers often check for
  optional tools.
- A tool's saved choice (P6c3c) isn't used for programs yet, because nothing
  saves one. Printed lines do use saved choices.
- Libraries a printed line asks for (nix-ld) can't go on a run's PATH, so
  they're not offered.
- Checking a search result fetches it into the Nix store as the user (to
  see its `bin`). At most 3 results per want; the store collects them later.

## check.sh

`scripts/check.sh` passed (fmt, clippy `-D warnings`, the workspace's tests on
a private headless Mango, the release build, `cargo deny check`: "all checks
passed"). `cargo deny` warns that `serde_derive 1.0.229` is yanked, the same
as before this change.

## Released

Dec 19 (Kyle: "Release M48 and M49"), together:
- **Gimbal Manager 0.69.0:** `a5b7ffa` (the version, on top of M48 `f2ca3ba`
  and M49 `9bde3fd`). Tag `v0.69.0` at `a5b7ffa`; check.sh passed on it
  (1,341 tests).
- **gimbal-nix:** main = stable = `7f9ef2a`: M48 `4e6afb4`
  (`lib/program-packages.nix`), M49 `be1d319` (apps.json `flakes`,
  `checks/apps-flakes`), then the input bump with CHANGELOG 0.69.0 and
  "Gimbal OS 094f370." under the Dec 18 weekly update. Kyle's system built
  from it.
- **Package cache:** gimbal-cache `24ecf37`, 14 paths, verified.
- Still not run: the build VM steps (drive not mounted).
