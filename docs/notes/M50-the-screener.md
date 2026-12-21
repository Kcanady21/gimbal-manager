# M50: the screener

Built Dec 21, 2026 by Claude (Kyle: "Build M50"; the brief's five choices at
their defaults) from `gimbal-manager-prompts/M50-the-screener.md`. Three
repos: gimbal-manager, gimbal-nix (`lib.trialApp`), gimbal-files (one menu
item). All local, not pushed.

## Step 0: what worked

- `pasta --config-net --pcap FIFO … -- strace -f -Y … bwrap --share-net …`:
  pasta outside, the sandbox shares the network it makes. DNS and HTTPS work,
  a request takes 0.25 s, and the capture has DNS names, connections and TLS
  names. The brief's `--info-fd`/`--block-fd` dance wasn't needed.
- pasta can't shorten packets, so the capture goes through a named pipe and
  only each packet's start is kept.
- strace names the program behind each connection (`-Y`).
- pasta and passt are one program that picks its mode by its name: start it
  through the `pasta` link.
- **pasta maps the person to root.** The sandbox maps them back
  (`--unshare-user --uid --gid`). Without that, installers ran as root and
  Electron, Discord and Zoom refused to start.
- Killing pasta leaves strace and bubblewrap running: Stop ends the tree.

## What's there

- gm-core: `netrec` (capture and strace readers), `screen` (labels, checks,
  known publishers, the record sent to the assistant, the "only stricter"
  merge, kept results), `protected` (the list of places, for M51 too),
  `project_folder` (Part G's rules), `assistant::screen_task`,
  `agents::SCREEN_INSTALLS`, `versions::Settings::try_apps`.
- gm-system: `netrec` (pasta, strace, the pipe), `trial` (the hidden Mango,
  60 s, the picture, building a .deb or AppImage as the person), `screened`
  (`~/.local/share/gimbal-manager/screened.json`, GitHub's checksums),
  `project_folder` (git, read only).
- gm-ui: `screen_ui`; the install command, .deb, AppImage and flake reviews;
  "Install anyway"; the switch under the Library's "When you install an app";
  `--install-folder`.
- `gimbal install FOLDER`; `gimbal install FILE.deb` says the label, and
  warning signs always ask, no by default, `--yes` or not.
- pasta, strace, grim and git are on Gimbal Manager's own PATH (`flake.nix`).

## Checked

- gimbal-manager: fmt, clippy, deny; 1,025 tests outside gm-ui and all 372
  gm-ui tests on private displays. gimbal-files: 1,487 tests, clippy, deny.
  gimbal-nix: `trial-app`, `apps-flakes`.
- **False alarms, install commands:** the 32 real installers that finished in
  the Dec 5 test set, read from their records: 0 flagged (3 before the rules
  were fixed). Kept as a test, `real_installers_arent_flagged`.
- **False alarms, trials:** Discord, Signal, Spotify, Brave Origin and Orca
  Slicer from this desktop, 15 s each with a scratch home: none flagged at the
  end. Signal was, until Chromium's own look-up of `~/.ssh` (`readlink`, to
  keep websites out of it) stopped counting; so was anything using curl, which
  opens `~/.ssh/known_hosts` on every request.
- **Caught:** a Python program opening `~/.ssh/id_rsa` and Chrome's cookies
  with no shell; one that only asks whether `~/.aws` exists; an autostart
  entry written during the trial.
- **Live**, the release build on a private headless Mango with a scratch home:
  an install command through its trial, the review and "Install anyway?"; a
  test .deb built through `lib.trialApp`, tried and labelled; a folder with an
  unpublished change sent to an open window (pictures of the .deb trial and
  the folder review in `m50-logs/`).

## Different from the brief

- **Known publisher is stricter:** the exact host of a vendor source, plus the
  repository's path on packagecloud.io. A whole domain would let
  drive.google.com in. "Matches what they published" is said only when a
  checksum was compared (GitHub releases). nixpkgs' source records aren't
  used: the index doesn't carry them.
- Results are in `screened.json`, not `apps.json`, which is root's.
- A folder with unpublished changes runs from a writable copy: builds write
  into their folder. The real one is never shown to the sandbox.
- A published flake folder goes the M49 way, which builds the branch's newest
  commit, not the folder's.
- The weekly run uses Gimbal's own checks only, on .debs and AppImages, and
  doesn't run the app, so it can't compare hosts. The assistant isn't asked
  (nobody is watching, and it may cost money). A flake's hosts are compared
  when it's updated from its page.
- "Run once" for an AppImage doesn't wait for the check.

## Limits

- X11-only apps can't draw on the hidden screen, and some quit (Zoom did).
  The review then says the trial shows very little.
- A flake's trial starts its first program with no arguments; PengVIn needs
  `gui`.
- During an install only shell commands show what was read; the trial sees
  every program, by full path.
- The Store's and the welcome's own vendor .debs install without a review, as
  before.

## Not checked

- The build VM steps (drive not mounted): the 29 vendor .debs, which are the
  real measure of the labels on .debs, and the install-script set run again.
- The assistant's look with a real model (needs Kyle's yes): only the
  stand-in.
- PengVIn's own build and trial after these changes.

## Found on the way

`scripts/check.sh` runs gm-ui's tests as one process, which slows down as it
goes (560 s, against about 230 s of work in three parts at once), so 20-second
waits sometimes run out in tests that have nothing to do with the change. In
three parts the whole suite takes 1 min 44 s with no timeouts.

## Released

Dec 21 (Kyle: "Release M50"): Gimbal Manager 0.72.0 (tag `39d9fd0`) and Gimbal Files 0.4.0 (tag `b38c51b`), gimbal-nix main=stable=`679038a`, cache `cda92fc` (14 paths, verified).
- Every check passed on both release commits; gm-ui's tests in three parts.
- gimbal-nix's M50 commit is `36678b2` after rebasing onto two weekly
  updates. Kyle's system built from the release.
- The packaged app was run on a private headless Mango before `stable`
  moved: pasta, strace and grim come from its own wrapper.
