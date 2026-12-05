# P5d: update checks for imported `.deb` apps

Built by Claude, Dec 5, 2026 (Kyle: "Okay, build P5d."). Brief:
`../gimbal-manager-prompts/P5d-deb-updates.md` (U1–U10, all decided by
Kyle). Evidence is in `../gimbal-nix-prompts/p5d-logs/`. Ships as 0.5.1
(U9).

## What changed for the user

- **Updates for imported `.deb`s (U1, U8):**
  - Once a day, and on "Check for updates", each imported `.deb` is checked
    with its developer.
  - A newer version shows as "Update available: version X" on its row and
    on its app page.
  - **Update** downloads the file and checks it (this package, amd64, newer,
    and the published SHA-256 when there is one), then installs it through
    gimbald. The download is then deleted from the disk, never trashed.
- **Where to check (U2):** gimbal-nix's hand list (`lib/deb-updates.nix`,
  27 apps):
  - 12 apt repositories (a flat one too: Sublime Text);
  - 7 GitHub release feeds;
  - VS Code's update service;
  - 3 links whose redirect names the version (Zoom, Discord, Cursor);
  - 4 links that never name it.
- **Apps not on the list (U3):**
  - **Downloaded from a GitHub release:** checked automatically. `.deb`
    installs now record where the browser saved them from.
  - **Otherwise,** the page says "Gimbal doesn't know where to check this
    app for updates", with two buttons:
    - **Set where to check…** takes a GitHub link, the vendor's apt line
      or a download link;
    - **Ask the assistant** shows when the assistant is on.
  - **Either way,** Gimbal checks the source for real and shows what it
    found ("Found version 1.2 at its apt repository at example.com.")
    before Save. A source that finds another package is refused.
  - **Saved sources** go in `~/.config/gimbal-manager/deb-sources.json`,
    with **Forget source** on the page.
- **Web search (U10):** before the assistant may search the web, Gimbal
  Manager asks "Let the assistant search the web?", with **Decline**,
  **Allow this time** and **Always allow**.
  - "Always allow" is the new switch in Settings → Assistant.
  - **Decline** answers from training, with "From the assistant's
    training, not the web: it may be out of date."
  - **Only Claude Code** can be given the web: `--tools
    "WebSearch,WebFetch"` with the same two allowed, plus `--restricted`,
    `--strict-mcp-config` and `dontAsk`. Checked with Claude Code 2.1.325.
  - **The other providers** answer from training, and the question isn't
    asked. Their own web tools are not checked yet (follow-up).
  - gimbal-manager's `CLAUDE.md` records the exception and D16.
- **The four apps whose link never names the version (U6),** Proton Pass,
  Proton Mail, Minecraft Launcher and Webex:
  - **Weekly:** checked once a week by downloading.
    `gimbal-manager --check-updates` runs from a user timer (gimbal-nix
    `desktop/update-check.nix`). The timer starts hourly; the program goes
    ahead only after a week, on AC, not metered, with 2 GB free, and in the
    night window (01:00–05:59) or after 15 idle minutes (logind's
    `IdleHint`).
  - **A newer download is kept,** so Update installs it without
    downloading again. Anything else is deleted at once.
  - **On demand:** their page has **Check now**.
  - The same weekly run does the cheap checks for every `.deb` and
    AppImage.

## How it's built

- **gm-core:**
  - `debver`: dpkg's version order. Every test answer was checked with
    `dpkg --compare-versions`; one of my first expectations was wrong and
    the code was right.
  - `deb_update`:
    - `SourceEntry` and `Source`, and `query` (hand list, then saved, then
      the GitHub download link; never by name);
    - `from_packages`, which resolves relative `Filename`s like Warp's
      `../../stable/…` on the same host, never above its root;
    - `from_vscode`, `from_redirect` / `version_in_url`,
      `from_github_releases` (skips drafts and prereleases, first 20
      releases);
    - `parse_source`, for pasted text including flat apt lines;
    - `names_match`;
    - `weekly_go` and `Moment`, U6's conditions.
  - `assistant`:
    - `Task`, with `request_for`, `agent_run_for(…, web)`, `parse_value`
      and `reply_text`. The translation task is unchanged through them;
    - `source_task` and `source_answer`;
    - `can_search_web`;
    - `Settings.web`.
  - `page`: the `.deb` row's `DebCheck` (Unknown, Known, Weekly) and
    `UpdateAvailable`, from `Updates.deb`.
  - `nixindex`: `debUpdates`.
- **gm-system:**
  - `deb_update`:
    - `check_source`, `check_one` and `check_all`, with the day cache
      `deb-updates.json`. Weekly apps keep their last weekly result and
      download;
    - `redirect`, which follows a link with a 1-byte range request, never
      downloading the file;
    - apt `Packages`, then `Packages.gz` through `gzip -dc`;
    - `verify_source`, `save_source` / `forget_source` and
      `download_check`.
  - `assistant::ask_value`, for any task, with `web`.
  - The `gm-debupdates` example checks a hand list live.
- **gm-ui:**
  - `Job::UpdateDeb` and `Job::CheckDebNow`;
  - `.deb` rows with Update;
  - "Check for updates" covers `.deb`s;
  - the page's `.deb` buttons, `source_dialog`, `web_question` and
    `ask_assistant`;
  - the Assistant page's web switch;
  - `weekly.rs` (`--check-updates`, `--now` skips the conditions).
- **gimbal-nix:**
  - `lib/deb-updates.nix`;
  - `apps.nix` puts it in the index as `debUpdates`;
  - `desktop/update-check.nix`: the user service and hourly timer, with
    `ConditionACPower`, `Nice=19` and idle CPU and I/O scheduling.

## Checks

- **[observed] `scripts/check.sh` passes:**
  - gm-core 98, gm-system 25;
  - gimbald 21 session tests and 1 unit test;
  - UI 50 headless (6 new for P5d);
  - the release build, and `cargo deny`.
- **The new UI tests:**
  - a `.deb` update offered and installed;
  - a download that's another package installs nothing;
  - a source set by hand: refused for another package, saved for its
    own, then forgotten;
  - the assistant's suggestion checked, with the training note;
  - the web question: Decline, Always allow saved, then not asked again;
  - Check now, not newer and then newer.
- **[observed] The hand list against the live sources** (build VM,
  `hand-list-check.txt`, 2026-12-05):
  - **All 27 entries work:** 23 found a version, and 4 are weekly.
  - **Three real updates exist already** since the Dec 4 test set: Claude
    Desktop 18.19841.1 → 18.35363.2 (apt), Cursor 3.32.25 → 3.33.23
    (redirect) and Teams for Linux 2.32.1 → 2.33.1 (GitHub).
  - **Found and fixed on the way:**
    - Bitwarden renamed its file `bit-Bitwarden-…` from 2026.11.0;
    - Warp's index names files relative to the repository (`../../`);
    - Brave's release list is over 4 MB at 50 releases, so the check
      reads the 20 newest;
    - Dropbox's apt repository is stuck at 2020 while its site has 2026, so
      it's left out (it shows "Gimbal doesn't know", where a user can set a
      source).
  - Real excerpts of Chrome's, Slack's, Steam's and Warp's indexes are now
    test fixtures (`crates/gm-core/testdata/apt/`).
- **[observed] The build VM, real vendors** (installed-style `gimbal`
  config with this tree, VM-only; `deploy-installed-style.log`):
  - **The index** carries the 27 entries, and the weekly user timer is
    loaded.
  - **Older versions imported** through the real gimbald, from the test set
    (`import-old-debs.log`): Teams for Linux 2.32.1, Claude Desktop
    18.19841.1, Minecraft Launcher 2.1.3.
  - **The weekly run** (`weekly-run.log`):
    - at 07:42 on a Saturday it declined: "outside the night window and the
      computer is in use";
    - `--now` found Claude Desktop 18.35363.2 and Teams for Linux 2.33.1,
      in 1.6 s;
    - it downloaded Minecraft Launcher, read 2.1.3 (not newer) and deleted
      the file: the downloads folder was empty and nothing was in the Trash;
    - a second run said "not due".
  - **Update through the app** (Broadway, the Apps tab's rows;
    `screens/`):
    - the rows showed "Update available: version 18.35363.2" and "… 2.33.1";
    - **Claude Desktop (apt):** downloaded, checked, then installed by
      gimbald ("Installed … version 18.35363.2", job 10). The toast said
      "Desktop application for Claude.ai is updated to version 18.35363.2.";
    - **Teams for Linux (GitHub):** the same way to 2.33.1 (job 11);
    - `apps.json` records each new download link, and the downloads were
      deleted after each install.
  - **Both updated apps start** (the test set's `xrun.sh` under Xvfb,
    `updated-apps-start.txt`, screenshots checked by eye): Teams for Linux
    shows its Microsoft sign-in window and Claude Desktop its "Claude for
    Linux" window.
  - **The build VM is back** on its normal config (`deploy-restore.log`).
    Its config now comes from gimbal-nix's working tree, so it already has
    the hand list and timer with Gimbal Manager 0.5.0, which doesn't know
    `--check-updates`. That's harmless in the VM, but it's why the gimbal-nix
    commit must ship together with the 0.5.1 input bump.
  - **Not done in the VM:**
    - "Get the latest version" when it *is* newer: there's no older
      fixed-link `.deb` to start from;
    - the assistant against a real model, which needs Kyle's yes;
    - the app page's `.deb` buttons, because GTK 4.24's Broadway server
      crashes on app pages (P5c). Headless tests cover them.

## Not done, or different from the brief

- **Web search** is offered for Claude Code only. The Anthropic, OpenAI and
  OpenCode web tools need checking against their current versions first.
  For those providers the question isn't asked, and the answer carries the
  training note.
- **The idle catch-up** reads logind's `IdleHint`. If Gimbal's session
  never sets it, a missed Sunday run waits for the next night window. The
  timer tries hourly.
- **GitHub:** only the 20 newest releases are read.
- **The weekly notifications** themselves are Kyle's later plan. The weekly
  run leaves the results ready for them.
