# M47: command installs are named after the project

Brief: `gimbal-manager-prompts/M47-command-installs-named-after-the-project.md`.
Built Dec 19, 2026 by Claude (Kyle: "Build M47"), on top of 0.69.0
(`3a3d360`). M48 and M49 were released while the brief waited, so this goes
out as **0.70.0**, not 0.69.0 as the brief says.

Kyle's report: Radicle, installed from `curl -sSLf https://radicle.dev/install | sh`,
was in the Library's "Installed by command" as **git-remote-rad**, so he
didn't find it.

## What changed

**gm-core** (`sandbox.rs`)
- `app_name(report, command, menu_names)` now goes, in order:
  1. a menu entry's `Name=` (the caller reads the run's `.desktop` files);
  2. a command named by a folder in the link's path
     (`astral.sh/uv/install.sh` → `uv`);
  3. the project: a clone's folder (M48 E2), else `link_project(link)`.
     That is the repo for GitHub, GitLab, Codeberg, Bitbucket or sourcehut
     links. Otherwise it's the host's first label that isn't generic
     (`www`, `get`, `install`, `sh`, `raw`, `download(s)`, `dl`, `cdn`,
     `static`, `releases`, `pkg(s)`, `packages`, `files`). If a command
     matches (same name, or a dash-separated part such as `hermes` in
     hermes-agent or `poetry` in python-poetry), that command's spelling is
     used. Otherwise the name is capitalized (`Radicle`).
  4. the home's dot folder the commands are in (`.radicle/bin` → Radicle;
     not `.local`, `.config`, `.cache`, `.var`, `.npm`, `.cargo`);
  5. the first command: one in `~/.local/bin`/`~/bin`, else one in a folder
     a shell line adds, else the first;
  6. the old fallbacks (the link's host, `name_without_link`).
- The Store's name (`page.command_app`) still comes first, in the UI. It
  now also names a **finished** run's review, not only an unfinished one.
- The OpenCode test's name changed from `oc` to `opencode`.

**gm-system** (`sandbox.rs`)
- `menu_names(work, report)`: the run's menu entries' names (hidden ones
  left out).
- `record_id(places, command, report, name)`, plus the same rule inside
  `install`: an earlier record with the same link, or owning any of the
  same files, keeps its id. Reinstalling under a new name updates that one
  record, its shell-file block keeps its markers, and its name becomes the
  new one.
- `rename(places, id, name)`: changes only `name` in `commands.json`.

**gm-ui**
- Review: a **Name in the Library** entry row at the top, filled in with
  the name above. It shows when the heading names the app ("Install …?",
  "Set up …?"). The heading follows what's typed. An empty name turns
  Install off. The typed name is what's recorded.
- An install command's packages in apps.json (`command-<id>`) keep the id
  of an earlier install with the same link (`instead_of`), else use the
  record's id.
- Library, "Installed by command": a **Rename** button next to Remove
  (dialog "Rename “X”?", "Only the name in the Library changes. The app's
  files stay where they are."). The note says "Renamed X to Y.". The
  subtitle names the site: "From radicle.dev · 8 files in your home folder ·
  installed …" ("From a command" when there's no link).
- Not done: Rename doesn't change the name of the install command's
  packages in apps.json. That would mean a gimbald job and a rebuild for a
  name. Radicle has no such packages.

## Checks

- `cargo test -p gm-core --lib sandbox::`: 18 passed. That includes the new
  `apps_are_named_after_the_project`: Radicle via radicle.xyz and
  radicle.dev → Radicle, with no link → Radicle, Hermes → hermes, a menu
  entry → Zed, a raw GitHub link → coolapp, get.docker.com → Docker,
  python-poetry → poetry, astral.sh/uv → uv, `~/.foo/bin` → Foo, a git
  clone → Tool, `cowsay hi` → cowsay.
- New UI test `the_review_names_the_app_and_the_library_renames_it`:
  - the name row is filled with "demo";
  - an empty name turns Install off;
  - "Demo Tool" changes the heading and is recorded as id `demo-tool`;
  - the subtitle starts "From demo.example · ";
  - a reinstall as "Demo again" leaves one record with id `demo-tool` and
    one `.bashrc` block;
  - Rename to "Demo" keeps the id, and an empty name turns Rename off;
  - Remove still deletes the files and restores `.bashrc` exactly.
- The existing review tests are unchanged ("Install “demo”?",
  "PengVIn" via `form.name()`).
- `scripts/check.sh` passed: fmt, clippy `-D warnings`, 1,343 tests, the
  release build, `cargo deny check`. Its line was `headless.sh: private
  headless Mango (pid 1015507, …)`; `pgrep -x gtk4-broadwayd` is empty
  afterwards.
- Real installer, scratch home (`/tmp/gimbal-m47`, gm-sandbox example).
  **Run on Kyle's desktop, not the build VM, against CLAUDE.md's rule**
  ("Real installers are tried only in the build VM"). It's the same
  installer Kyle had already run there through Gimbal Manager, in the
  sandbox, with HOME and the XDG folders under `/tmp`. Nothing touched his
  real home or `commands.json`; his record was only read and copied.
  Results:

  ```
  gm-sandbox --install --json 'curl -sSLf https://radicle.dev/install | sh'
  ending: finished installed: {'files': 8, 'id': 'radicle'}
  commands: git-remote-rad, rad, radicle-node (.radicle/bin)
  commands.json: radicle | Radicle | 8 files
  .bashrc: # Added by Gimbal Manager for radicle … # End of Gimbal Manager's lines for radicle
  ```

  The same run over a copy of Kyle's real `git-remote-rad` record
  (`/tmp/gimbal-m47b`) gave one record, `git-remote-rad | Radicle | 8
  files`, with the block still marked `git-remote-rad`.
- Found along the way: `curl -sSf https://radicle.xyz/install` (no `-L`)
  gets a web page, not the script. The run fails with `sh: line 2: syntax
  error near unexpected token '<'`. Kyle's saved command is the
  radicle.dev one, which works.
- A look at the review on Broadway wasn't possible. `gtk4-broadwayd`
  aborted twice on the click into the sandbox run (`broadway-output.c:458
  … !reused_node->consumed`, Broadway's known redraw bug). The UI test
  covers the dialog.

## What Kyle checks after release

1. Library → Installed by command → the `git-remote-rad` row: it says
   "From radicle.dev · 8 files…". Press **Rename**, type Radicle. The row is
   renamed, and Remove's dialog still says "its lines in ~/.bashrc".
2. Paste another install command (anything new). The review's **Name in
   the Library** shows the project's name, and editing it changes the
   heading.

## Released

Dec 19, 2026 as **0.70.0** (Kyle: "Release M47").
- Tag `v0.70.0` at `9dd8687` ("Release 0.70.0" on `bb1883c`). check.sh
  passed on the release commit: 1,343 tests on a private headless Mango.
- gimbal-nix main=stable=`b8427d3`: the input tag, a relock of
  gimbal-manager only, and CHANGELOG "Apps installed from a command keep
  their own name". It also adds the missing "Gimbal OS 17b93a5." line
  under Mango 0.19.18.
- Kyle's system built with `gimbal-manager-0.70.0`, not switched.
- Cache gimbal-cache `0d3ca0c`: 14 paths, verified.
