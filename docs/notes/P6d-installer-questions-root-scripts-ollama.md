# P6d: installer questions, `sudo bash` scripts, and an Ollama recipe

Built by Claude, Dec 5, 2026 (Kyle: "Build as written"). Brief:
`../gimbal-manager-prompts/P6d-installer-questions-root-scripts-ollama.md`
(A1–A7, B1–B5, C1–C5, R1, Claude's defaults). Logs are in
`../gimbal-nix-prompts/p6d-logs/`. Gimbal Manager 0.10.0 (local);
gimbal-nix `cddbb4a` (`localBinInPath`) and `52cc780` (the recipe), local.

## Part A: the installer's questions, in the run dialog

- **A terminal of its own (A1):** inside the sandbox the command runs
  under util-linux `script` (`-q -e -f -E never`), so it has a
  pseudo-terminal Gimbal Manager made; `--new-session` stays. Without
  `script` it falls back to the old plain run.
- **When it's asking (A2):** after 1 second of quiet, either the
  unfinished line reads as a question (`gm_core::sandbox::question`: a
  yes/no choice, or text ending in `? : ] ) >`), or one of the last eight
  finished lines does (`question_in_lines`: a yes/no choice, a `?` at the
  end, or a `:` after words such as "press", "enter", "choose"). The
  finished-line case was added after the test set: flyctl's `(Y/n)`,
  Homebrew's "Press RETURN/ENTER to continue …:" and goose's menus print
  their question and then a newline (and the menu below it).
- **The answer row:** Yes / No for a yes/no question; otherwise a text
  field with Send and "Use the default (…)" (Enter alone). A secret
  question (password, passphrase, token, API key, secret, private key)
  gets a password field (A4). New output hides the row.
- **Answers are typed into the terminal** with a carriage return (Enter):
  Deno's prompt reads keys and wanted `\r` (found in the build VM).
- **The review lists the answers (A3):** "Your answers to the installer",
  each "You answered: …"; a secret reads "an answer was typed (not
  shown)" and is never kept, logged or saved (A4).
- **Time (A5):** the time limit counts only time not spent waiting for an
  answer. Stop works at any point.
- **Output (A6):** carriage returns and colour codes are cleaned for the
  log and the review; `TERM` stays `dumb`.
- **Scripted answers (A7):** `gm-sandbox --answer TEXT` (repeatable; the
  default when none are left; `!stop` presses Stop), and `"answers"` in
  `scripts.json`. gm-sandbox also stops a question asked more than 8 times
  in a row (it isn't taking the answer).

### New, found by the test set: full-screen screens

atuin's installer runs `atuin setup`, a full-screen screen (the
terminal's alternate screen) that prints nothing the run dialog can show
and waits for keys: the run timed out after 15 minutes. Now, 1 second
after an installer opens a full-screen screen, Gimbal Manager sends
Escape, then `q` and Ctrl+C three seconds apart, then stops the run, and
the log says "(Gimbal Manager can't show the installer's full-screen
screen, so it was closed.)". atuin's setup closes on Escape ("Setup
cancelled, nothing changed") and its script finishes. **For Kyle:** the
alternative is to stop and tell the user instead; Claude's default closes
it, since such screens are optional setup steps the user can run later.

## Part B: scripts piped into `sudo bash`

- **The fake sudo runs a shell given its script on standard input**
  (`sudo bash`, `sudo -E bash -`, B1) inside the sandbox, as the user, with
  `GIMBAL_SANDBOX_ROOTSHELL=1`; the `sudo bash` line itself isn't recorded.
- **Different from the brief: `sudo sh -c '…'` is not run.** Its commands
  stay one recorded root line, as before. Docker's script writes `sudo -E
  sh -c 'echo … > /etc/apt/sources.list.d/docker.list'`: a redirection
  can't be recorded, so running it failed the script ("Read-only file
  system"); the translator already reads those lines.
- **Inside such a shell (B2):** the sandbox's fakes record root lines;
  `install cp mv ln mkdir rm tee chmod chown tar` (and `gpg`, below) aimed
  outside the home folder and `/tmp` are recorded with the exact command
  and act as if they worked (`tee` passes its input on, `tar` reading a
  pipe drains it); inside the home folder they run for real.
- **`id` and `whoami` answer root (B3)** inside such a shell, and for
  `sudo id -u` anywhere (not recorded: it changes nothing). `$EUID` can't
  be faked: a script checking only it still sees the user (known limit).
- **Plain `sudo cmd` (B4)** is recorded, not run, as before, except: a
  file command or `gpg` under sudo now acts as if it worked outside the
  home folder (recorded once). Found by the test set: Tailscale's `sudo
  mkdir -p --mode=0755 /usr/share/keyrings` and Ollama's `sudo install …
  -d /bin` ran the real tool and failed once these tools were wrapped.
- **`gpg`**, new: Gimbal OS has no gpg, so NodeSource's `curl … | gpg
  --dearmor -o /usr/share/keyrings/nodesource.gpg` stopped its script. In
  the sandbox `gpg` is always there: for root, an `-o` outside the home
  folder is recorded and the key drained; otherwise the real gpg, or
  "command not found" where there is none.
- **Redirections inside a root script** (`echo x > /etc/foo`) still fail
  ("Read-only file system"); a script without `set -e` carries on. None in
  the set does this inside `sudo bash`.
- **What the translator makes of them (B5):** NodeSource's 13 lines (apt,
  keyrings, sources) are all "not needed"; rclone's six (`cp rclone
  /usr/bin/rclone.new`, …) are "can't do yet" (the NixOS rclone is offered
  first).

## Part C: the Ollama recipe (gimbal-nix `52cc780`)

- `recipes/ollama.nix`: `services.ollama.enable` with `package =
  pkgs.ollama-vulkan` (C1); 127.0.0.1:11434; no models downloaded.
- Its index entry (C2): links `ollama.com/install.sh`; covers `useradd …
  ollama`, `usermod … ollama`, `ollama.service`, `systemctl … ollama`,
  `/bin/ollama`, `/lib/ollama`; **`ownCovers`** (C3) `install -d /bin`,
  `tar -C /`, `systemctl daemon-reload`, which count only when the command
  is one of the recipe's own links (`translate::judge`, with a test).
  `usermod -a -G ollama $USER` is covered and needs nothing (C4).
- **[observed] in the build VM (C5)** (`p6d-logs/ollama-recipe.log`, with
  a VM-only `gimbal.recipes.ollama.users`, never committed):
  `ollama.service` active, `OLLAMA_VULKAN:true`, CPU fallback (the VM has
  no GPU), `ollama --version` 0.40.17, `ollama list` answers, listening on
  127.0.0.1:11434 only. The VM is back on the normal config
  (`p6d-logs/deploy-normal.log`).
- **[observed] Ollama's script in the test set** matches the recipe and
  all 12 of its root lines are the recipe's.

## Checks

- **[observed] `scripts/check.sh` passes** (`p6d-logs/check.log`): gm-core
  123 (questions, finished-line questions, ownCovers, answers), gm-system
  31 (real sandbox: questions through its terminal incl. a password and a
  line-ending prompt; waiting doesn't count toward the limit; `curl … |
  sudo -E bash -` with root lines, `id`, a home write, plain `sudo`
  file commands, `sudo sh -c`, `gpg`; a full-screen screen closed),
  gimbald 29, UI 75 (yes/no, secret, typed answer and default in the run
  dialog; answers in the review).
- **The test set (R1):** see "The test set" below.

## The test set

`scripts.json` changes: answers for rustup, elan (`[""]`), Starship
(`["y"]`) and goose (`["", "!stop"]`); new expected results for rustup,
NodeSource, rclone, goose and Ollama (now `"recipe": "ollama"`); notes
rewritten for the scripts P6d changed. What the new results say:

- **rustup** answers its menu (1, the default), installs the stable
  toolchain (rustc 1.100.1; 9 commands answer `--version`), then exits 1:
  NixOS has no `cc` linker. **elan** answers, then stops on "$HOME differs
  from euid-obtained home directory" — only in the test set, whose scratch
  home isn't the account's home (the app's sandbox home is at the real
  path; rustup prints the same warning and goes on).
- **Starship** answers "y", then stops: no `/usr/local/bin` on NixOS.
- **flyctl** answers "(Y/n)" with the default; **Homebrew** answers
  "Press RETURN", then stops at `/usr/bin/install` as before; **atuin**
  finishes (its setup screen closed).
- **goose** answers the usage-data question, then is stopped at its
  provider sign-in (`!stop`, as a user would press Stop).
- **Deno** (both links) answers "Edit shell configs to add deno to the
  PATH? (Y/n)" and "Set up completions?" with the default. It draws its
  own cursor after the question (`(Y/n) █`); question text now drops it
  (a gm-core test; changed after the final run, display text only).

**[observed] The final run** (gm-sandbox 0.10.0 against gimbal-nix
`52cc780`, `p6d-logs/test-set-final.log`, `results/2026-12-05/`): 38
scripts, 38 pass; coverage complete; 187 library entries, 0 without their
file; the slowest script took 25.6 s (it was 15 minutes per stuck script
before the fixes). The first P6d run had 7 fails (Docker, Tailscale,
Ollama, atuin, flyctl, goose, Homebrew): the fixes above are what they
found.

## Not done, or different from the brief

- `sudo sh -c '…'` isn't run (above), and full-screen screens are closed
  (new); both from the test set's findings.
- **Released as v0.10.0** (`219eefe`, Kyle: "Release 0.10.0") with gimbal-nix main = stable = `1ae60e5` (`52cc780` the recipe, `cddbb4a` localBinInPath, the input bump); deployed to the build VM (`p6d-logs/deploy-1ae60e5.log`: gimbal-manager-0.10.0, gimbald answers, `~/.local/bin` first on PATH) and the package cache refreshed (`publish-cache-1ae60e5.log`, signed narinfo checked).
- Real hardware (Kyle, on the laptop): an installer that asks (rustup's
  command) answered in the dialog; Ollama's command → the recipe →
  `ollama run` a small model. Not done here.
