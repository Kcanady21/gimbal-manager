# P5a: AppImages in the Apps tab

Built by Claude, Dec 4, 2026 (Kyle: "Start with the AppImage brief"). Brief:
`../gimbal-manager-prompts/P5a-appimages.md`. Part 1 (install, run once,
remove) is here; part 2 (update checks) follows in its own section once built.
gimbal-nix holds the builder (`lib/appimage-app.nix`). Evidence is in
`../gimbal-nix-prompts/p5a-logs/`.

## What it does

- **Opening an AppImage** (double-click, "Install an AppImage…", or
  `gimbal-manager FILE`) shows a preview. A file is told apart from a `.deb`
  by its content, not its name (`open_file`).
- **The preview never runs the file (B2).**
  - The SquashFS offset comes from the ELF header (`e_shoff + e_shentsize ×
    e_shnum`, the way nixpkgs' `appimage-exec.sh` computes it).
  - `unsquashfs -o OFFSET` then extracts only the top-level desktop file,
    `usr/share/applications/*.desktop` and the metainfo, into a private
    scratch folder that is removed afterwards.
  - Symlinks are followed by hand and never out of the image: absolute
    targets are taken as inside it, and `..` past the top is refused.
- **Identity (B5).**
  - The id is the desktop file's name, made safe.
  - Version comes from `X-AppImage-Version`, then the metainfo's newest
    release, then the file name.
  - The publisher is the metainfo's developer name, else "Unknown publisher".
- **Kinds (B1).** Type 1, DwarFS images and anything Gimbal can't read are
  refused for "Add to apps" with the brief's sentence, but can still "Run
  once". Other architectures and non-AppImages are "This isn't an AppImage
  for this computer."
- **Buttons (B8).**
  - **Run once** (the default) starts `appimage-run FILE` as the user and
    installs nothing.
  - **Add to apps and run** installs through gimbald, then starts the
    installed app by its desktop file (`<id>.desktop`, from
    `gio::AppInfo::all()`), else `/run/current-system/sw/bin/<program>`.
    It never starts the download, and a failed install starts nothing.
- **NixOS version first (B7).** gimbal-nix's index has an `appimages`
  section (`lib/appimage-nixpkgs.nix`, keyed by desktop id or lowercased
  name). The preview offers it as recommended, with "The AppImage is newer"
  or "The NixOS version is as new or newer". `InstallNixpkgs` accepts those
  attributes (`Index::by_attr`).
- **Where it came from (B9).** The browser's `user.xdg.origin.url` is read
  through GIO's `xattr::` attributes (no new crate). Only https links are
  kept; gimbald checks again.
- **The list** shows "AppImage · version X · from PUBLISHER" with Remove.
  The install buttons moved from the group header to their own row under
  it: three buttons squeezed the heading into a narrow column (seen in
  Broadway).

## gimbald: `InstallAppImage(h appimage, s url, s file_name)`

Same polkit action, job and lock as `InstallDeb`:
1. copy from the descriptor (4 GiB cap);
2. read the header and runtime again;
3. `unsquashfs` the same few files with gimbald's own `unsquashfs` (on its
   PATH, `nix/gimbald.nix`);
4. refuse an id that a `.deb` or another kind of app already has;
5. `sha256sum`, store name `<id>-<version>.AppImage`,
   `nix-store --add-fixed`, GC root;
6. `apps.json` `appimages` entry (with `updateInfo` from `.upd_info`);
7. rebuild, and put everything back on failure.

`file_name` is only the last place a version is read from: gimbald gets the
file as a descriptor and would otherwise record "unknown" where the preview
shows the version from the name. `Remove(id)` handles AppImages, and the GC
root goes after a good rebuild.

## gimbal-nix

- `lib/desktop-libs.nix`: the library list, moved out of `lib/deb-app.nix`.
  The `.deb` builder's derivations are unchanged:
  `vcjpl95gnldwwc1j461aixpxpk31893b` (patch) and
  `c48wcidr2m617cd4xzivz89g8fz9r7xl` (FHS) for the same test entry, before
  and after.
- `lib/appimage-app.nix` is `appimageTools.wrapType2` plus that library set.
  - It installs the AppImage's desktop file as `<id>.desktop`, with `Exec=`
    pointing at `$out/bin/<program>` (arguments kept) and `TryExec=` dropped.
  - It installs `usr/share/icons`, or `.DirIcon` as `pixmaps/<id>.png|svg`
    when the theme has no icon.
- `apps.nix`:
  - reads `appimages`;
  - asserts no id clashes with `debs`;
  - adds the index's `appimages` section;
  - makes Gimbal Manager the default app for `application/vnd.appimage` and
    `application/x-iso9660-appimage`. `programs.appimage.binfmt` stays, so
    AppImages still run from a terminal.

## Checks

- **[observed] `scripts/check.sh`** passes: fmt, clippy, 117 tests (gimbald
  14, gm-core 59, gm-network 2, gm-system 9, UI 33), the release build and
  `cargo deny`. The new tests:
  - **gm-core:**
    - the header (type 1, a DwarFS image, the wrong architecture, not ELF,
      a header pointing past the file);
    - `.upd_info` read from a hand-built ELF;
    - update-information parsing;
    - identity from the desktop file, metainfo and file name;
    - store names;
    - reading an extracted image, with links out of it refused and two
      desktop files refused;
    - `apps.json` round trip and id clashes;
    - the index lookup.
  - **gm-system:** a real `mksquashfs` image behind a fake runtime: read,
    type 1 refused but runnable, a `.deb` not taken for an AppImage.
  - **gimbald session tests:**
    - install with its store copy, GC root and update information;
    - a reinstall updates it, and a non-https link isn't kept;
    - Remove;
    - a failed build puts everything back;
    - type 1 and junk refused with nothing written and no rebuild;
    - an id clash with a `.deb` refused.
  - **UI:**
    - Run once records the file and installs nothing;
    - Add to apps installs, then starts the installed app, with the row and
      the toast;
    - a failed add starts nothing;
    - the NixOS version is offered first and installs instead;
    - a type-1 AppImage can only run once.
- **[observed] `checks.x86_64-linux.gimbald`** (sandboxed NixOS VM test)
  adds an AppImage run (`gimbald-vm-test.log`):
  - polkit allows root;
  - gimbald's own `unsquashfs` reads it, and the version comes from the
    file name;
  - the real `nix-store` stores it;
  - the rebuild fails there, as for the `.deb`, so `apps.json` and the GC
    root are put back and `incoming/` is empty.
- **[observed] Real AppImages in the build VM** (`downloads.txt`,
  `inspect.txt`, `build.txt`, `screens/`): Kdenlive 26.08.3 (Qt), LocalSend
  1.19.0 (Flutter) and Obsidian 1.15.1 (Electron).
  - Each SHA-256 matched its publisher's: GitHub's release digests, KDE's
    `.sha256` file.
  - `gm-apps inspect-appimage` read each in under 0.1 s, with the right
    ids (`org.kde.kdenlive`, `org.localsend.localsend_app`,
    `md.obsidian.Obsidian`), names and versions, and LocalSend's
    `gh-releases-zsync` update information.
  - Stored with `nix-store --add-fixed` and built with
    `lib/appimage-app.nix`, each has its program, its desktop file pointing
    at it, and hicolor icons (9, 3 and 8 sizes).
  - Started on a virtual X display, each showed its first window
    (screenshots).
- **[observed] The UI in Broadway** (`screens/ui-*.jpg`), against the
  stand-in gimbald: the preview with the NixOS choice and "The AppImage is
  newer", then "Add to apps and run", the toast, and the row.

## Not done

- **gimbald's success path with a real rebuild.** The main test VM's
  gimbald rebuilds `#gimbal` with the locked Gimbal Manager. The success
  path is covered by the session tests and by building the real AppImages
  with the same builder.
- **Seeing the installed app in the real launcher and opening it from
  there.** That needs a desktop login on the VM or Kyle's machine after the
  next release.
- **Part 2,** the update checks.
