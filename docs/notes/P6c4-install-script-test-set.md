# P6c4: the test set of real install scripts

Built by Claude, Dec 5, 2026 (Kyle: "Build as written"). Brief:
`../gimbal-manager-prompts/P6c4-install-script-test-set.md` (T1–T10,
Claude's defaults). The set and its baseline are in
`tests/install-scripts/`; the check log is in
`../gimbal-nix-prompts/p6c4-logs/`.

## What it is

`tests/install-scripts/run.sh`, run from the desktop with the build VM up,
runs 38 real install scripts in Gimbal Manager's real sandbox in the VM,
checks every library entry in gimbal-nix's `lib/deb-depends.nix`, and
writes `results/<date>/REPORT.md`. It exits non-zero on any fail.

- **The set (T2), 38 scripts:** all 31 links in gimbal-nix's
  `install-commands.nix`, run as the vendor option runs them (Brave's
  two shown Ubuntu); the Docker and Tailscale recipes' scripts (shown
  Ubuntu); and five Gimbal has no entry for: NodeSource, Ollama, nvm, Oh
  My Zsh, Homebrew. Each uses the vendor's documented command.
- **Expected (T3):** how it ends, the Gimbal entry and recipe the command
  matches, the commands it installs, whether Install into a scratch home
  works, which commands answer `--version` (T6), and each root line's
  verdict by `line_key`. Toolchain installers (aider, poetry, pnpm,
  Volta) are checked by their main commands only.
- **Results (T4):** pass, changed or fail, as the brief says; coverage
  fails when a link in Gimbal's index has no script (checked with the
  app's own matching, so a documented command that stops matching its
  entry also fails).
- **Libraries (T5):** each entry's library output (`lib.getLib`, what
  nix-ld and `deb-app.nix` use) must hold the file the Debian name
  promises. `libraries.json` lists 28 names that don't follow Debian's
  pattern (`libgcc-s1` → `libgcc_s.so.1`) and 9 entries with no library
  to check (GStreamer plugins, two programs).
- **`gm-sandbox --json` (T8)** prints the run, each line's verdict and
  key, and `knownAs`/`recipeFor`; `--install` adds the install result.
- **When (T7):** before every release that touches translation, written
  into the release steps in `SCOPE-APPS.md`, and whenever Kyle asks.

## What the first runs found

### Fixed here (clear bugs)

1. **Lines lost from the sandbox's record** (gm-system `sandbox.rs`): in
   `curl … | sudo tee …` both sides record at once, and each record was
   written in pieces, so two could interleave and the garbled one was
   dropped. Brave's and Tailscale's runs lost a root line on one run of
   two, and rclone's `sudo bash` was lost every time. A user's review
   could miss a line the script needs.
   - **[observed]** the old recorder, 400 concurrent records: 11–29
     garbled per run; one write per record: none.
   - **[observed]** the real-sandbox test now runs eight `curl | sudo tee`
     at once: the old recorder failed it 5 of 5 times, the fix passed 5
     of 5. Brave, Brave Origin, Tailscale and Docker then passed three
     repeats in a row in the VM.
2. **Brave's installer stopped shown Ubuntu:** it checks `apt-get -v`,
   and the fake apt answered nothing. Both now say `apt 2.7.14 (amd64)`
   (Ubuntu 24.04's), unrecorded. Brave's run now reaches its apt lines
   and translates `brave-browser` / `brave-origin`, as P6a meant.
3. **chezmoi's documented command didn't match its entry:** `sh -c
   "$(curl -fsLS get.chezmoi.io)"` has no `https://`, so the app never
   offered the NixOS chezmoi. The command reader now takes a bare host
   after `curl` or `wget` as a link (skipping option values), with tests.
4. **Four library entries pointed at the wrong library version**
   (gimbal-nix `8000941`, local): `libicu72` and `libicu74` → `icu`
   (78); `libxml2` → libxml2 2.15 (`libxml2.so.16`, Debian's is `.so.2`);
   `libjpeg8` → libjpeg-turbo's default (`libjpeg.so.62`). Now `icu72`,
   `icu74`, `libxml2_13` and `libjpeg8`, each checked in the VM to hold
   the right file. These entries are used only when an imported `.deb` or
   an install script names them, so no system grows.

### For Kyle to decide (in the baseline as expected results)

- **Gimbal OS had no `unzip`** (Gimbal Files reads zips with its own
  code, so nothing brought the command): the bun, Deno (both links), fnm
  and Oh My Posh installers stopped at once ("unzip is required"). **Kyle:
  "Yes, add unzip"** → gimbal-nix `ae8965c` (`base.nix`; pushed, main = stable, cache
  refreshed, Kyle: "Push it"). **[observed]**
  deployed to the build VM (`p6c4-logs/unzip-deploy.log`) and the set run
  again: all five now finish, and bun 1.4.5, Deno 2.9.8 and Oh My Posh
  33.4.2 answer `--version`. fnm puts its program in `~/.local/share/fnm`
  and adds it to PATH in `.bashrc`, so the review shows the shell lines,
  not a command. The baseline was updated: 38 pass.
- **Gimbal OS didn't put `~/.local/bin` on PATH:** direnv's installer
  stopped (no writable folder on PATH), and a command an installer drops
  in `~/.local/bin` (Claude Code, uv, …) wasn't found in a new terminal
  unless the script also edited a shell file. **Kyle: "Turn on
  localBinInPath too"** → gimbal-nix `cddbb4a` (`base.nix`, local); a
  login shell in the build VM has `/home/kyle/.local/bin` first on PATH.
  The sandbox matches it (gimbal-manager 0.9.2, local): its home has an
  empty `~/.local/bin` (not copied unless something lands in it) and it's
  on the sandbox's PATH. **[observed]** the set run again: direnv now
  installs and answers `--version` (2.38.2); nothing else changed; 38
  pass.
- **Questions the sandbox can't answer:** rustup, elan and Starship stop
  at their first question; goose installs, then stops at its setup
  question. There's no terminal in the sandbox. Each of these has a NixOS
  version Gimbal offers first. Options: leave it; say so in the review
  ("The installer stopped to ask a question"); or run documented
  non-interactive flags where vendors publish them.
- **Scripts piped into `sudo bash` are never run in the sandbox:** the fake
  sudo stops at `bash`, so NodeSource's and rclone's installers record
  only `bash` (can't do) and nothing inside them. Running such a script
  with the fake sudo, as the user, would record and translate its root
  lines.
- **Ollama:** 12 root lines Gimbal can't do (its binary in `/usr`, a
  system user, a systemd unit). NixOS has `services.ollama`: a recipe
  candidate (T9).
- **Expected to fail on NixOS:** Homebrew (`/usr/bin/install`), Oh My Zsh
  (no zsh).

## Checks

- **[observed] `scripts/check.sh` passes** (`p6c4-logs/check.log`):
  gm-core 118 (2 new: `--json`, bare links), gm-system 27 (the real-run
  test now with the race and `apt-get -v`), gimbald 29, UI 72.
- **`check.py`'s tests:** 13 (`python3 -m unittest test_check`), on
  saved runs: a recipe line left uncovered fails; a translated line gone
  unknown fails; a new not-needed line and a new can't-do line outside a
  recipe are changed; a differently wrapped line passes; a failed
  download fails; a command that stops starting fails; a command matching
  another entry fails; coverage; a missing library file fails; toolchain
  installers by main commands.
- **[observed] The baseline** (`tests/install-scripts/results/2026-12-05/`,
  against gimbal-nix `fdb36fe` + `8000941`): 38 scripts, 38 pass;
  coverage complete; 187 library entries, 0 without their file. Each
  script took 0.1–14 s.

## Not done, or different from the brief

- **New links aren't added by themselves.** Gimbal stores a link's
  normalized key, not the vendor's full command, so a new link makes the
  coverage check fail until its command is added to `scripts.json` (the
  README says how).
- **"Checked by hand against the script's source":** I checked each
  expected list against what the run printed and recorded (the logs are
  in `raw/`), and every failure's reason. I didn't read all 38 scripts
  line by line.
- **The set runs only against the VM's deployed gimbal-nix.** The VM was
  deployed from `git archive HEAD` (`fdb36fe` + `8000941`), not
  `tools/deploy`, because gimbal-nix's working tree has someone else's
  uncommitted `mango-displays-monitor-identity.patch` edit.
- **Released as v0.9.1** (`d909d95`, Kyle: "Release 0.9.1") with gimbal-nix
  main = stable = `444727c` (the library fix `8000941` and the input
  bump); the package cache was refreshed (`publish-cache-444727c.log`).
