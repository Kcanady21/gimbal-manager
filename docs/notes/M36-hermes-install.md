# M36: Hermes installs cleanly, a stopped run says what to do, and a desktop-app choice

Built by Claude, Dec 10, 2026 (Kyle: "Build M36"). The brief is
`../gimbal-manager-prompts/M36-hermes-install.md`. Kyle's answers to its
three questions (Dec 10): an unfinished run offers only Don't install / Try
again; skip Hermes's own setup in the sandbox; the desktop app is essential
("Gimbal is a GUI first OS").

Version: Gimbal Manager 0.46.0, **RELEASED Dec 10** (Kyle: "Release M36"):
tag `v0.46.0` at `b414eb0` ("Release 0.46.0" on top of `421099f` + notes
`4ac8f99`); gimbal-nix main=stable=`2dfba4f` (input bump, CHANGELOG 0.46.0,
and "Gimbal OS 1f87a90." under 0.45.0). Kyle's whole system built with it
(`gimbal-manager-0.46.0`). Package cache gimbal-cache `296a593` (14 paths,
verified with `nix store verify` about a minute after the push). check.sh on
the release commit: everything passed except the known search-scroll flake;
it passed alone, and the rest of the workspace, the release build and
`cargo deny` passed.

## H0: what Hermes hung on

Reproduced with `examples/gm-sandbox` (the run Gimbal Manager does, from a
terminal) in a scratch root (`GM_SANDBOX_ROOT=/tmp/gimbal-m36-h0`), Hermes
v1.0.1, the original command `curl -fsSL …/install.sh | bash`.

**Answer: Hermes's own "Help improve Hermes?" menu, at the very end of
`hermes setup`, waiting for a key that no one could see to press.**

- After "Start chatting: hermes", the installer's process tree was
  `bash -x -s` → `hermes setup` (Hermes's Python), in `wait_woken` with
  standard input on `/dev/tty`. The trace's last lines were `stage_setup` →
  `has_terminal` → `hermes setup`: the setup stage had not returned, so the
  gateway stage never started.
- `hermes setup` ends every flow in `_record_setup_completed` →
  `offer_consent_if_undecided` → `curses_radiolist("Help improve
  Hermes?", …)`. The run's `config.yaml` had no `telemetry:` answer, so the
  offer runs.
- Gimbal's sandbox gives scripts `TERM=dumb`. Python's curses doesn't
  refuse a dumb terminal: run in the same pty set-up (`script -q -e -f -E
  never`, `TERM=dumb`) with Hermes's own Python 3.14, a two-line curses menu
  printed **1,920 spaces** (it "clears" a 24 × 80 screen by writing
  blanks), then the menu text with no newline, then waited in `getch()`.
  There is no full-screen switch (`ESC[?1049h`), so Gimbal's full-screen
  check (atuin's, P6d) never fired. The text doesn't end like a question,
  so the question check didn't fire either. Nothing showed; the run waited
  until Kyle pressed Stop.
- Hermes's first menu ("How do you want to power Hermes?") fell back to
  numbered text instead, which is why that one worked.

### Two more Gimbal bugs the reproduction found

1. **A progress line taken for a question.** Hermes prints "Checking out
   v1.0.1 (attempt 1 of 2)" and is quiet for a second while git works. It
   ends in ")", so Gimbal asked it as a question. In the reproduction, the
   "1" meant for the power menu was sent there, sat in the terminal and was
   read by the menu later. In Kyle's run the dialog would have shown that
   line as a question. Fixed: a line starting with an -ing word that asks
   nothing, or ending in "(N of M)", is progress (`gm-core`
   `reads_as_progress`).
2. **The log lost every question.** A question moved from the output to
   the dialog and was never written back, so Kyle's log couldn't show what
   was asked. Fixed in H2.

The sandbox run also claimed Hermes's free trial ("Nous free tier: welcome
trial claimed on this machine" in its `agent.log`) inside a throwaway home.
H3 stops that.

## H1: a run that didn't finish says what to do

- `sandbox_ui::show_review` hands a run that didn't finish (Stopped,
  TimedOut, Failed) to the new `show_unfinished`. It is never an install
  review: no Install or Set up, no check boxes.
  - Heading: "You stopped Hermes Agent's installer" (Stopped), or
    "Hermes Agent's installer didn't finish".
  - Body, first sentence: "Nothing on your computer has changed." Then,
    for a failure, "The installer ended with an error (code N); what it
    printed is under Details."; for the time limit, "It ran for 15 minutes
    without finishing, so Gimbal stopped it."; when the run had left files,
    "It had got as far as putting Hermes Agent in the sandbox's home
    folder, but Gimbal doesn't install a run that didn't finish."; then
    "Try again runs the installer from the start." and where the log is.
  - Buttons: **Don't install** (default and Escape; throws the sandbox
    away) and **Try again** (fresh run, with the "Tell the script this is"
    choice kept). Details and the answers given stay readable.
- A finished run's review keeps Install / Set up; its Cancel now reads
  **Don't install**.
- **Stop asks first.** The run dialog's Stop (and Escape) opens "Stop the
  installer?" ("Nothing has been installed yet, and you can try again
  later.", Keep going / Stop). Keep going brings the run's dialog back; the
  run never paused. If the run ends while the question is open, it's closed.
- The welcome's row (after "Didn't install: "): "you stopped its installer.
  Nothing changed; try again from the Store.", "its installer didn't
  finish. Nothing changed. Its output is in …", "you chose not to install
  it." (Don't install after a finished run), "its installer didn't run."
  (`welcome::command_failure`, from the new `AppsPage::last_sandbox_ending`).

## H2: the log says where a run stopped

- `Control::ask` writes "(Gimbal Manager asked you: …)" and
  `Control::answer` writes "(You answered: …)" (`Answer::shown`, so a
  secret stays "an answer was typed (not shown)") into the output, the run
  dialog's log and the saved log.
- `Control::stop` (Stop, the time limit, or a full-screen screen that won't
  close) first notes "(Still running when it was stopped:)" with every
  program under bubblewrap (from /proc, without bwrap and script) and "(The
  last commands it ran:)" with the trace's last 10 lines. They're written
  after the run's unfinished last line.
- **A curses screen on the dumb terminal is now seen** (`gm-core`
  `drawn_screen`: 400 or more spaces in a row in one chunk). It's handled
  like a full-screen one: after a second, Escape, then `q`, then Ctrl+C
  three seconds apart, then Stop, with the note "(Gimbal Manager can't show
  the installer's full-screen screen, so it was closed.)". Ordinary output
  afterwards means it closed, and no more keys are sent. For Hermes's
  offer, Escape means "Not answered; Hermes will ask again".

## H3: Hermes installs without stalling

Both of the welcome's Hermes commands (`gm-core` `HERMES_DESKTOP`,
`HERMES_TERMINAL`) pass `--skip-setup --no-gateway-service` to Hermes's
installer, which then skips its `setup` and `gateway` stages: no
questions in the sandbox, no free-tier claim, no login service.

- Reproduced with the desktop command (`GM_SANDBOX_ROOT=/tmp/gimbal-m36-desk`,
  Hermes v1.0.1): "✓ Gateway service declined", "✓ Hermes Agent install
  complete", **Finished in 302.7 s**, no question asked.
- When Hermes is installed, the welcome's row reads "Installed · open
  Hermes Agent from your apps to set it up" (desktop) or "Installed · type
  hermes in a terminal to set it up" (terminal only), the new
  `AppState::DoneOpenIt`.
- **The desktop app asks its own questions when first opened** (seen, see
  H4): "Set up your agent", with appearance, "Share usage stats?" and Skip
  setup / Continue.

## H4: Desktop app or Terminal only

Kyle: "The desktop option is essential, Gimbal is a GUI first OS."

- `StarterApp` has `variants` (`Variant { label, line, next, command }`).
  Hermes has **Desktop app** (the default, `HERMES_DESKTOP`) and **Terminal
  only** (`HERMES_TERMINAL`). The welcome's Hermes row shows a dropdown
  (`wl-variant-hermes`). `plan_picked` uses the chosen way's command, and
  `StarterApp::runs` finds the app from either command. The Store's Hermes
  entry opens the welcome with Hermes ticked, so it gets the same choice.
- The sandbox offer and the run dialog name the way in a sentence ("It
  installs Hermes's desktop app and its hermes command. Building the
  desktop app takes a few minutes." / "It installs only the hermes
  command, for a terminal.").
- D16: Hermes is in the AI group, so its row and dropdown hide with it.

### Step 0, part 2: the desktop build on Gimbal OS works

- `--include-desktop` builds the Electron app in the sandbox
  (`electron-builder --dir`) into
  `~/.hermes/hermes-agent/apps/desktop/release/linux-unpacked/Hermes`
  (341 MB). The whole `~/.hermes` is **4.9 GB, 239,459 files** (Node
  modules for rebuilding on update 1.8 GB, tools 1.5 GB, caches 1.3 GB).
  The run took about 5 minutes on Kyle's desktop.
- **The installer writes no menu entry.** Hermes writes
  `com.nousresearch.hermes.desktop` and its hicolor icons only when
  `hermes desktop` runs. So `HERMES_DESKTOP` ends with `&& "$HOME/.local/bin/hermes"
  desktop --build-only`. Rerun in the sandbox (`/tmp/gimbal-m36-desk2`):
  "Desktop packaged app is up to date (content stamp matches)" (no second
  build), "Desktop launcher entry installed: ~/.local/share/applications/
  com.nousresearch.hermes.desktop", icons in
  `~/.local/share/icons/hicolor/*/apps/hermes.png`. The entry:
  `Exec=~/.local/bin/hermes desktop --skip-build` (absolute), `Icon=hermes`,
  `StartupWMClass=com.nousresearch.hermes`. Gimbal's review lists it as a
  menu entry and Install copies it with the rest.
- **Libraries:** `ldd` on the unpacked `Hermes` with nix-ld's path
  (`/run/current-system/sw/share/nix-ld/lib`) finds every library (27
  missing without it). Nothing to add to gimbal-nix.
- **It opens on Mango.** The sandbox's home copied to the path it was
  built for, then `hermes desktop --skip-build` (the menu entry's command)
  on a private headless Mango (its own `XDG_RUNTIME_DIR`, `~/mango/build-local/mango`,
  empty config), with no D-Bus: "Using Chromium's user-namespace sandbox
  (setuid helper not needed)", then a Wayland window with "Loading the
  desktop app…", and about a minute later Hermes's own **"Set up your
  agent"** screen over its Chats page (v1.0.1). Screenshots:
  `../gimbal-manager-prompts/m36-logs/desktop-loading.png`,
  `desktop-first-run.png`.
- The desktop app starts Hermes's gateway by itself (`hermes gateway run`,
  re-parented to the user's systemd), even with `--no-gateway-service`.
  That's Hermes's design for its desktop app, not a login service. It was
  stopped by PID after the check.
- No AppImage fallback was needed.

### The review's command list

The desktop run left 178 programs in `bin` folders (Node modules, Python
venvs, ffmpeg). The review listed every one as "Command: …". Now
`Report::shown_commands` lists the ones in `~/.local/bin` or `~/bin` when
there are any (Hermes: hermes, hermes-acp, hermes-agent), else the first 8,
and one more row says "And N more programs inside its folders". The app's
name comes from the first listed command.

### Install's copy and the welcome

Install copies a run's files off the main thread with no dialog open, and
the welcome checked whether the app was there as soon as the dialogs
closed. With Hermes's 5 GB desktop app it would have said "Didn't install"
and then "Installed …" a minute later. Now `AppsPage::copying` is set
for the copy (the Store's note says "Copying Hermes Agent into your home
folder…"), and the welcome waits for it as well as for the dialogs.

## Live check (Dec 10, release build, private display)

Broadway crashed twice with its known `reused_node->consumed` assertion
(the second time as the run dialog's progress bar started pulsing), so the
check ran on a **private headless Mango** instead: its own
`XDG_RUNTIME_DIR`, the app on Wayland with scratch `HOME` and `XDG_*`
under `/tmp/gimbal-m36-live`, clicks through M33's virtual-pointer helper,
typing through `wtype`, pictures through `grim`. Screenshots and the log in
`../gimbal-manager-prompts/m36-logs/live-*`.

- Welcome → A few choices (AI features on, else D16 hides Hermes) → Apps,
  search "hermes": the row shows **Desktop app ⌄** beside "Install
  command"; the menu offers Desktop app ✓ / Terminal only.
- Terminal only, ticked, Install 1 app: the Store's offer reads "It
  installs only the hermes command, for a terminal." above the usual text;
  the run dialog says the same.
- **Stop** → "Stop the installer?" (Keep going / Stop). **Keep going**:
  the run's dialog came back and the run carried on. Stop → Stop: **"You
  stopped Hermes Agent's installer"**, "Nothing on your computer has
  changed. It had got as far as putting Hermes Agent in the sandbox's home
  folder, but Gimbal doesn't install a run that didn't finish. Try again
  runs the installer from the start. Its output is saved in …", "Tell the
  script this is", Details, and only **Don't install** / **Try again**.
- The saved log ends with "(Still running when it was stopped:)" naming
  `git -C …/tree checkout --force --detach v1.0.1` and git's
  `remote-https` fetch from GitHub, then "(The last commands it ran:)"
  with the trace's last lines. "Checking out v1.0.1 (attempt 1 of 2)"
  stayed a line in the log, not a question.
- **Two bugs found live, then fixed.** (1) When the second run finished,
  "Stop the installer?" popped up over the screen: the run's end closes
  its dialog with `force_close`, which sends the dialog's close response
  ("stop"). Stop now asks only while that run is still the page's run.
  (2) After the run, reading what it did took about a minute (122,763
  files, 3.1 GB for Terminal only) with no dialog open, and the welcome's
  wait loop moved on: Hermes would have been marked "Didn't install". This
  gap was there before M36, but it was short for small apps. The page's
  `busy` flag (it was `copying`) now spans the run's end to its next
  dialog, as well as Install's copy. Both are in
  `stop_asks_first_and_a_stopped_run_offers_only_dont_install_and_try_again`
  (no Stop question and not busy once the review is up).
- Try again → finished in about 1½ minutes; the review "Install
  “hermes”?" lists hermes, hermes-acp and hermes-agent from `~/.local/bin`,
  then "And 134 more programs inside its folders", `~/.hermes` (122,763
  files · 3.1 GB) and the shell lines; **Don't install** / Run again /
  Install. Install copied it (about a minute; the "Installed …" toast),
  and `hermes --version` runs from the scratch home: "Install method: git,
  Python: 3.14.9".
- **Rechecked on the fixed build** (fresh scratch home, same path): the
  run ended after ~1½ minutes with **no** Stop question; the review came a
  minute later; Install; the welcome's Done page: **"1 app installed.
  Hermes Agent · Installed · type hermes in a terminal to set it up"**
  (`live-welcome-done.png`).

## Checks

- `scripts/check.sh` on the final tree: **all checks passed** (fmt,
  clippy `-D warnings`, tests on a private headless Mango: gm-core 398,
  gm-system 64, gimbald 63, UI 215; release build; `cargo deny`). Earlier
  runs of the same tree hit the known search-scroll flake
  (`searching_opens_the_page_at_the_setting`) once; it passed alone and in
  the final run.
- New tests: gm-core `questions_are_told_from_progress` (more cases),
  `a_curses_screen_on_the_dumb_terminal_is_seen`, `shown_commands` in the
  report test, `hermes_installs_its_desktop_app_unless_told_terminal_only`;
  gm-system (real bubblewrap) `a_stopped_runs_log_says_what_it_was_doing`,
  `a_menu_drawn_on_the_dumb_terminal_is_closed`; UI
  `stop_asks_first_and_a_stopped_run_offers_only_dont_install_and_try_again`,
  `a_failed_or_timed_out_run_says_nothing_changed`,
  `the_welcome_offers_hermes_as_a_desktop_app_or_terminal_only`,
  `the_sandbox_offer_says_which_way_hermes_installs`,
  `the_welcome_says_how_a_command_app_didnt_install`.

## Still for Kyle's hands (after the release)

- On his desktop: the welcome (or Store → Pick apps), Hermes with
  **Desktop app**: about 5 minutes in the sandbox, the review (menu entry,
  `~/.hermes` ~4.9 GB), Install, then open **Hermes** from the launcher and
  see "Set up your agent". Not done end to end through Gimbal here: the
  desktop variant was checked in the sandbox driver and by opening the app
  on a private Mango, and the welcome path with Terminal only.
- His Dec 10 attempt left nothing installed (the sandbox was thrown away);
  the saved log is in `m36-logs/kyle-hermes-run-dec10.log`.
