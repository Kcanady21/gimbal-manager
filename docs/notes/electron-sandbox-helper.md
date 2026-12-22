# Electron's sandbox helper in the screener

Built Dec 21, 2026 by Claude from Kyle's brief "make the setuid warning
recognise Electron's sandbox helper". Committed Dec 22, not released.

## What changed

- Every file a `.deb` makes setuid is one finding, from its scripts and its
  data archive's modes together (gm-core `setuid.rs`):
  - **Verified** (closed row "Also checked"): checks A to E pass.
  - **Unverified** (a notice in sight): A to D pass, the file isn't in the
    table.
  - **Other** (a warning, as before): "Installs a program that starts with
    root privileges no matter who runs it: PATH".
- The first two are `Screened.notes`, which never touch the label.
- `maint.rs` reads maintainer scripts as shell without running them. What it
  can't follow (eval, `sh -c`, python, the app's own programs, unknown
  variables, `sed -i`…) fails check C.
- `scripts/electron-sandbox-hashes.py` makes `data/electron-sandbox.json`.
  Look-ups are by hash and architecture; no network at scan time.
- `examples/gm-screen-deb` prints what the screener says about `.deb` files.

## Fixed on the way

- Any setuid file whose path ended in `chrome-sandbox` used to be skipped
  without a word, wherever it was and whatever it held.
- `chmod 04755` (five digits) wasn't seen.

## Louder than the brief

- A folder above the helper that doesn't belong to root fails check B.
- A hard link to the helper fails check B.
- Check B compares files by where they end up, not only by their written path:
  `/lib/x` and `/usr/lib/x` are one file once installed, and so is a file
  reached through a link in the package. Two files in one place, or a link or a
  folder others can change above either name, fail it. (Found Dec 22: a package
  with the real helper under `/lib` and another file under `/usr/lib` was
  Verified.)
- A package whose scripts aren't sh or bash, or are over 256 K characters,
  fails check C.

## Gaps found, not built

- Missed in scripts: `install -m 4755`, `dpkg-statoverride`, and symbolic
  modes other than `u+s`, `+s` and `g+s` (`a+s`, `u=rwxs`).
- Caught already: `chmod u+s`, `chmod +s`, `setcap`.
- setgid: `chmod 2755`, `g+s` and package modes are caught, but the first
  and last are worded as "runs as its owner (setuid)". A setgid
  `chrome-sandbox` is still skipped.
- Nothing says when an update adds a new setuid file: the weekly run only
  compares labels.
- The other script checks read only the first 2,000 lines of a package's
  scripts, so something after that isn't seen by them.
- Gimbal OS never runs maintainer scripts and leaves `chrome-sandbox` out
  (gimbal-nix `lib/deb-app.nix`), so on Gimbal OS these files don't get root
  privileges. The messages say what the package would do elsewhere.

## Before this change

`gm-system`'s `the_view_shows_ubuntu_and_the_stand_ins` fails in the
rust-gtk nix-shell on the unchanged code too (0.73.0).
It needs the patched
session-bus filter: it passes with `GIMBAL_DBUS_PROXY` set to the full path of
the installed Gimbal Manager's `xdg-dbus-proxy`.

## Real packages (Dec 21)

The table holds all 301 stable x64 releases of Electron 36 to 45: only 12
different files, one per major version, except 36 (changed at 36.9.0) and 37
(changed at 37.5.0). The 11 Electron `.deb`s in Kyle's Nix store (7 Claude
Desktop, 3 RStudio, 1 Vibe) all match: these vendors ship the file untouched.

A new major version needs `scripts/electron-sandbox-hashes.py` run again; it
fetches only releases that aren't in the table. Until then its apps show the
Unverified notice.
