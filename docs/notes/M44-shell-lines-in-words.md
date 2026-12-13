# M44: the review's choices in plain words

Brief: `../gimbal-manager-prompts/M44-shell-lines-in-words.md` (Dec 13, 2026,
from Kyle after the 0.54.0 Hermes install). Built Dec 13 by Claude, for
**0.55.0**. Commit locally; Kyle pushes.

## What changed

### Shell lines (Parts A–C)

- **`gm_core::shell_lines`** (new): reads one installer's lines for a start-up
  file into parts, each with plain words and what leaving it out means:
  - a folder added to where a terminal looks for commands (every spelling:
    `export PATH=…`, `PATH=…; export PATH`, `$PATH:` at either end, the
    guarded `case`/`[[ … ]]` forms, fish's `fish_add_path` and `set -gx PATH`),
    naming the commands the run put there;
  - "Not needed: Gimbal OS already does this" for `~/.local/bin` and any folder
    already on Gimbal Manager's own PATH (home written as `~`);
  - loads a file (`. F`, `source F`, `[ -s F ] && \. F`; rustup, deno, atuin,
    nvm, railway, elan and SDKMAN! by name);
  - starts a program's set-up (`eval "$(x init bash)"`, `x init fish | source`;
    zoxide, starship, mise, atuin, fnm and a few more say what they add);
  - a setting (`export NAME=VALUE`; values that look like keys or tokens are
    never shown), a shortcut (`alias`), Tab completion, or "Gimbal can't tell
    what this line does" with the line.
  The lines' own variables are followed (pnpm's `$PNPM_HOME`, fnm's
  `$FNM_PATH`, nvm's `$NVM_DIR`). The words never say PATH, source or export.
- **The review** (`sandbox_ui::shell_section`): heading "Lines it adds to your
  terminal's settings" and one sentence on why installers add them. Each file
  is a row titled by what it's for ("Each terminal window you open
  (~/.bashrc)", "When you log in (~/.profile)", "You don't use this shell" for
  another shell's file), the parts' words, the "without it" sentence (typing
  its commands first), and the lines themselves inside the row.
  - **Nothing needed** (Hermes): no check boxes, one sentence: "hermes also
    wanted to add ~/.local/bin to the folders your terminal looks in for
    commands, in ~/.bashrc and ~/.profile. Gimbal OS already does that, so
    nothing is added." with "Show the lines". Install adds no shell lines.
  - Otherwise ticked wherever your shell reads that file, **even if you don't
    have it yet** (Kyle, Dec 13: "Yes, tick them"; his home has no
    `~/.bashrc` or `~/.profile`). Install makes the file with only Gimbal's
    marked block, and Remove deletes it again once that's gone. The exception:
    a new `~/.bash_profile` or `~/.bash_login` would stop bash reading
    `~/.profile` at login, so those start unticked unless you have them, and
    the row says why (`shell_lines::hides_profile`).
- **`~/.profile` on Gimbal OS** (B1, checked Dec 13): greetd starts the session
  through the user's login shell. `gimbal-session`'s environment has
  `__NIXOS_SET_ENVIRONMENT_DONE=1` (set by `/etc/profile`, which only a login
  shell reads) and `~/.local/bin` on its PATH, with `SHLVL=0`. A login bash also
  reads `~/.profile`, so the row says "Read when you log in; apps you open from
  the menu see it too, after your next login."
- **`gm-sandbox --json`** gives each shell edit a `kinds` list (`adds-folder`,
  `already-done`, `loads-file`, `sets-up`, `setting`, `shortcut`, `completion`,
  `unknown`) for the test set (C2). `commands.json` is unchanged (C1).

### "Tell the script this is" (Part D)

- Kept on screen as "Tell the script this is" with **Gimbal OS** and **Ubuntu
  24.04** (Kyle: not "NixOS"). Each choice has a sentence under it: Gimbal OS =
  "The installer sees this computer as it is…", Ubuntu = "…Gimbal turns the
  Ubuntu steps it records into Gimbal OS software. Use it when an installer
  says your Linux isn't supported or needs apt."
- Changing it renames the button: **Run again as Ubuntu** (review), **Try again
  as Ubuntu** (didn't-finish dialog); back to the run's own choice, the old
  label.
- Who chose it: "Gimbal shows this installer Ubuntu: it only supports
  Debian-based Linux." when the Store's entry asked for Ubuntu.
- Why Ubuntu may help (`gm_core::sandbox::other_linux_reason`): "It checked
  which Linux this is and tried apt-get, which Gimbal OS doesn't have. It may
  only support other Linux versions; Gimbal can translate its Ubuntu steps."
  with a **Run again as Ubuntu** button (when the run installs nothing, as
  before).
- No sign either way: the row moves to "Run it showing another Linux" after
  Details.
- An installer that talks about NixOS (`gm_core::sandbox::nixos_said`: NixOS
  with "not supported"/"use nixpkgs", `nix-env -i`, `nix profile install`,
  `nixpkgs#`, `nix-shell -p`): "The installer said: “…”", and **Install the
  NixOS version instead** when the Store has the app.
- Back end: `Distro::ThisSystem`'s comment records that installers see NixOS
  (`ID=nixos`, `DISTRIB_ID=nixos`; only the display names say Gimbal OS);
  `gm-sandbox --distro nixos` works.

### Found on the way: `gimbal install URL` with the Manager closed

`gimbal-manager --install-command TEXT` (what `gimbal install` runs for an
install-script link, M39) and `--welcome-app ID` stopped with "Unknown option"
when Gimbal Manager wasn't already open: only the bare flags were taken out
before GApplication read the arguments, not these two with their values. Now
`own_flags_removed` takes out every flag of Gimbal Manager's own and the value
after those two. Seen in the live check: the first run opened nothing and
logged "Unknown option --install-command"; after the fix the sandbox offer
opened.

## Checks

- `scripts/check.sh` passed, also after the default-tick change (fmt, clippy `-D warnings`, the tests on a private
  headless Mango: gm-core 470, gm-ui 266, gm-system 73 and the rest, the
  release build, `cargo deny`). One earlier run failed gimbald's
  `a_gimbald_that_dies_mid_job_is_reported_not_waited_for` (an empty list, a
  timing race in its fake rebuild); M44 doesn't touch gimbald, the suite
  passed 3 of 3 alone, and the next two full runs passed.
- New tests: `shell_lines` (7: Hermes's line as already done, every PATH
  spelling, the test set's real lines for pnpm, fnm, volta, rustup, deno,
  atuin, railway and nvm, set-ups, completions, shortcuts, a hidden token,
  unknown lines, no PATH/source/export in the words, files by purpose, the
  "without it" order); `sandbox` (the Ubuntu reason, an installer talking
  about NixOS); gm-ui: `lines_gimbal_os_already_has_are_one_sentence_and_not_added`
  (Install leaves `.bashrc` as it was and makes no `.profile`),
  `each_file_says_what_it_is_for_what_its_lines_do_and_what_leaving_them_out_means`,
  `tell_the_script_says_what_each_choice_does_and_when_it_applies` (and never
  says NixOS), `the_hint_says_why_and_runs_again_as_ubuntu`,
  `with_no_sign_the_row_waits_under_details`, `the_store_says_it_chose_ubuntu`,
  `an_installer_that_refuses_nixos_is_quoted_with_the_nixos_version_offered`,
  `own_flags_and_their_values_are_kept_from_gapplication`,
  `needed_lines_are_ticked_even_without_the_file_but_not_a_new_bash_profile`
  (no shell files at all: `.bashrc` and `.profile` ticked, a new
  `.bash_profile` not, and Install makes `.bashrc` but no `.bash_profile`).
- **Live** (`../gimbal-manager-prompts/m44-logs/live.sh`): the release build on
  a private headless Mango, a private D-Bus whose services also had the
  scratch folders, `HOME` and `XDG_*` under `/tmp/gimbal-m44-live`, two real
  sandbox runs of inline installers through `--install-command`, a click
  through M33's virtual pointer, pictures with grim:
  - `install-command-offer.png`: the sandbox offer, opened by
    `--install-command` with the Manager closed (the fix above).
  - `hermes-review.png`: Hermes's two lines → the one sentence, "Show the
    lines", and the Linux row under "Run it showing another Linux".
  - `demo-review.png`: a new folder and a setting in `.bashrc` → the row
    titled "Each terminal window you open (~/.bashrc)" with the words and the
    "without it" sentences.
  The red bar on top is the test Mango config's `drag_tile_small`, unknown to
  `~/mango/build-local` (not Gimbal Manager).
  A first attempt had started the private bus with the real `HOME`, so the
  services it started (portal, permission store, gvfs, gimbal-portal) ran with
  it for a few seconds; nothing under `~/.local/share/flatpak/db`,
  `gvfs-metadata`, `dconf` or `recently-used.xbel` changed, and nothing was
  left running. Everything was stopped by PID afterwards.

## For Kyle

- Not done: the install-script test set's `--propose` run in the VM for the
  new `kinds` (C2).

## Released (Dec 13, 2026)

Kyle: "Release M44". **0.55.0**: tag `v0.55.0` at `2d20997` (M44 `6f04224`,
default ticks `5d4c295`, version `2d20997`); `scripts/check.sh` passed on that
commit. gimbal-nix main=stable=`126c228` (input bump, CHANGELOG 0.55.0 and
"Gimbal OS ef092aa." under 0.54.0). Kyle's system built without switching
(`gimbal-manager-0.55.0`). Cache gimbal-cache `9e0c0a4`, 14 paths, verified.

## What Kyle checks after `gimbal update`

1. Store → install something by its install command (Hermes Agent, Terminal
   only, is quick): the review's "Lines it adds to your terminal's settings"
   is one sentence and nothing to tick.
2. An installer that adds a folder of its own (deno: `curl -fsSL
   https://deno.land/install.sh | sh`): the rows say what each file is for and
   start ticked; after Install, a new terminal finds `deno`.
3. With Gimbal Manager closed, `gimbal install https://…/install.sh` opens the
   Store's sandbox offer.
