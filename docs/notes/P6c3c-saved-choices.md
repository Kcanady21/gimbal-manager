# P6c3c: your own recipes, as saved choices

Built by Claude, Dec 5, 2026 (Kyle: "Build as written"). Brief:
`../gimbal-manager-prompts/P6c3c-saved-choices.md` (C1–C9, Claude's
defaults). Evidence is in `../gimbal-nix-prompts/p6c3c-logs/`. Version
Released as v0.9.0 (`2275187`, Kyle: "Release 0.9.0"); gimbal-manager
only (C9): gimbal-nix main = stable = `fdb36fe` is the input bump; the
package cache was refreshed (`publish-cache-fdb36fe.log`).

## What changed for the user

- **What you settle is remembered (C1).** After an install whose system
  part worked, each line you settled with something ticked (a package, a
  library or a recipe) is saved as your choice. Saved means the ones you
  chose with **Choose…**, the assistant's ticked picks, and saved choices
  you used again. "Not needed" and "can't do" answers aren't saved, and
  nothing is saved when the install fails or is cancelled.
- **The same line in any script (C2)** is then settled the same way.
  `sudo`, `sh -c`, quotes, redirections and an `apt-get install`'s options
  and package order don't matter (`sudo -E sh -c 'apt-get -y -qq install
  libheif1 libvips42'` matches `apt install libvips42 libheif1`). Only
  whole lines match: one more package is a different line.
- **In the review (C3)**, a saved line joins "Changes to the system" as
  **Your choice: vips (libraries for prebuilt programs)**, with the line
  and the day chosen, ticked. Gimbal's own recipes and packages always come
  first. Each saved package is checked again before the review opens; one
  that's gone, unfree or broken (or a recipe Gimbal no longer has) goes
  back under "What Gimbal can't do yet", with "Your earlier choice can't be
  used: unfreeapp-1 isn't free software."
- **Choose… (C5)**, AI on or off: each line under "What Gimbal can't do
  yet" is a row with **Choose…**. It opens a search of Gimbal OS's software,
  filled in with the line's apt packages and run straight away. Each result
  has a tick and Program or Libraries, with the library hint (`libvips42`
  looks like a library) choosing the default. Gimbal's recipes are listed
  underneath. **Use** checks the picks (`nix eval`: exists, free, not
  broken), then the row says "Your choice: …" with a tick, and the button
  becomes **Change…**. Lines chosen this way aren't sent to the assistant.
- **With AI off (C4)**, saved choices and Choose… work the same, and
  nothing mentions AI: the vanilla walk passes on the review, the Choose
  dialog and the list.
- **Library → Installed by command → Saved choices (N) (C7)** lists each
  choice (what it installs, the line, the day, the link) with **Forget**.
  The group also shows when there are only saved choices. Unticking a saved
  choice in a review skips it that time only.

## How it's built

- **gm-core:**
  - `choices.rs`: `Kind` (package, library, recipe), `Pick`, `Choice`,
    `Choices` (parse, `to_json`, `find`, `upsert`, `forget`), `describe`;
  - `translate::line_key` (the match), `translate_with` and
    `Verdict::Saved`, used only where Gimbal's own judgement is `Unknown`;
    `Translation::saved()`.
- **gm-system `sandbox.rs`:** `Places::choices_path`, `read_choices`,
  `write_choices` (temp file, then rename) and `today()`.
- **gm-ui `sandbox_ui.rs`:**
  - `check_saved` runs before the review: the saved choices for this run's
    unknown lines, each pick checked again (`SavedCheck { usable, refused
    }`);
  - the review's "Your choice" rows (`ReviewForm.saved`) and the
    `Unsettled` rows with Choose… (`ReviewForm.unsettled`);
  - `choose` / `ChooseForm` / `search_into` / `use_picks`;
  - `install` adds the ticked picks to the same recipe jobs and translated
    entry as the assistant's. `ReviewForm::choices` gathers what to save
    (the assistant's only for lines this run recorded), and `save_choices`
    runs once the last system job succeeded;
  - `refresh_home` adds the Saved choices row; `show_choices` lists them.
- **No gimbald or gimbal-nix change:** gimbald's `InstallTranslated` and
  `InstallRecipe` already take and check these.
- **The terminal drivers** (not shipped): `gm-sandbox` translates with the
  saved choices and gains `choose LINE KIND=VALUE…`, `choices` and
  `forget LINE`; `gm-apps` gains `install-libraries ID NAME ATTR…`.

## Checks

- **[observed] `scripts/check.sh` passes** (`check.log`): gm-core 116 (5
  new), gm-system 27 (1 new), gimbald 29, UI 72 (5 new), the release build
  and `cargo deny`.
- **New tests:**
  - **gm-core:** the file round-trips and refuses a newer schema; lines
    match through `sudo`, `sh -c`, options and package order but not with
    a package more or less; a newer choice replaces and the same one keeps
    its day; Gimbal's recipe beats a saved choice;
  - **gm-system:** saved whole, read back, an unreadable file says so;
  - **UI (headless, stand-in lookups and assistant):**
    - the assistant's ticked picks are saved after the install (only the
      recorded line). The same command again shows "Your choice", ticked,
      installs it, and the assistant isn't asked;
    - with AI off: a saved choice applies, Choose… searches, picks
      Libraries, installs and saves, and the vanilla walk passes on the
      review and the dialog;
    - a saved package that's now unfree goes back to "can't do" with the
      reason, and stays saved;
    - an install that fails saves nothing;
    - Library → Saved choices → Forget each, and the group hides again.
- **[observed] The build VM, real Nix and gimbald** (an installed-style
  config with this build, VM-only; `vm-choices-flow.log`,
  `vm-choices-install.log`), run as kyle with a local test script served
  from the VM (`sudo apt-get install -y libvips42`, plus a home-folder
  command):
  - the real sandbox recorded the line, and the translator called it
    `Unknown`;
  - **the search Choose… runs**, on the real `nix search`, 0.76–0.83 s per
    word: `libvips42` finds nothing; `libvips` finds vipsdisp, gi-vips and
    pyvips; `vips` finds `vips` 8.18.7 first;
  - **the check**, on the real `nix eval`: `vips` free and not broken, a
    made-up name none, `vscode` not free;
  - **saved, then the same command again:** `Saved(… Library "vips" …)`;
  - **installed through the real gimbald** (`install-libraries`, the
    entry the review makes): a 12 s rebuild, `apps.json` had `libraries:
    ["vips"]`, and nix-ld had `libvips-cpp.so.42` (the library Debian's
    `libvips42` provides). Remove took it out again;
  - **Forget** (by a differently written line, `apt install libvips42`),
    and the next run was `Unknown` again.
  - The VM is back on its normal config with 0.8.0 (`deploy-restore.log`),
    its test files are deleted, and it's shut down as it was.

## Not done, or different from the brief

- **The file's shape:** each choice holds a list of `picks` (`{ "action",
  "value" }`), not one action with values. One line can need several kinds
  (`apt-get install nginx libfoo1` became a program and a library in the
  assistant test).
- **The review's widgets weren't clicked in the VM.** Broadway there shows
  the window and takes clicks, but typed text never reached the command
  field, so the GUI couldn't be started on the test command. The VM
  check drove the same functions through the terminal drivers; the
  headless tests cover the widgets.
- **Search order:** for `libvips42` the right package is the fourth result
  (after vipsdisp, gi-vips and pyvips). Choose… shows them all with
  descriptions, so it's a reading job, not a wrong pick.
- **Promotion into gimbal-nix** (C8) stays for later.

## Real hardware (Kyle, on the laptop)

1. An install command with a line Gimbal can't do: **Choose…** a package,
   install it, then run the same command again and see "Your choice".
2. Library → Saved choices → Forget.
