# M54: updates for .deb apps that carry their own updater

Built Dec 23, 2026 by Claude (Kyle: "Build both", the brief and the sign-in
fix). Brief: `gimbal-manager-prompts/M54-apps-with-their-own-updater.md`.

**Released Dec 23, 2026 as 0.76.0** (Kyle: "Release M54"): tag `v0.76.0` at
`62cfbdd`, gimbal-nix main = stable = `3e00096` (on that morning's weekly update
`15f6481`), cache `9dba8b0`. On the release commits: 1,489 tests passed, and
Kyle's whole system was built before `stable` moved.

From Kyle's report: Mistral Vibe (a `.deb`) had an update that Gimbal Manager
didn't show, its own update failed, and it asked for a sign-in at every start.

## What changed

**A. A new kind of update source.** `Source::Electron` reads electron-updater's
`latest-linux.yml` (gm-core `deb_update.rs`): the version, and the amd64
`.deb` with its SHA-512, which the download is now checked against. In
gimbal-nix's list it's `NAME.electron = URL`; pasted into "Set where to check…"
it's any `….yml` address. For an app off the list, a fourth step reads the
app's own `resources/app-update.yml` (gm-system `own_updaters`).

**B. The app's own Update button.** `gimbal-room` gives an app with
electron-updater two stand-ins, `dpkg` and `pkexec`, first on its PATH
(`ownupdate.rs` in gm-core and gm-system; links to `gimbal-room` in
`libexec/gimbal-room/stand-ins`). They read only the command lines
electron-updater uses. The `.deb` must be the app's own; it opens in the usual
preview. Works with the room on, recording and off. They answer 126
("cancelled") at once: waiting would freeze the app, and on success
electron-updater restarts the old store copy.

**C. Nobody is called up to date unless they were checked.** "Check for
updates" names the apps Gimbal can't check and those whose check failed, and
their rows say so. A pinned app with no source said "Up to date"; it now says
Gimbal doesn't know where to check.

**D. Vibe stays signed in** (gimbal-nix `lib/deb-extra-flags.nix`).
- Electron picks where to keep secrets by the desktop's name, doesn't know
  `mango`, and reports `basic_text`; Vibe then refuses to save its sign-in.
  Vibe starts with `--password-store=gnome-libsecret`.
- Vibe's own login entry named `/nix/store/…-vibe-1.13.0/opt/Vibe/…`: one
  version, outside its room and without the option. `gimbal-room fix-entries`
  gives such entries the lasting command. gimbal-nix runs it at login and when
  `~/.config/autostart` or `~/.local/share/applications` changes. An entry
  allowed out of an On room gets the same.

## Found on the way

- **The screener trusts the hosts in the update list.** Vibe's feed is on
  `storage.googleapis.com`, where anyone can put files. Shared hosts now count
  by bucket (`SHARED_HOSTS` in `screen.rs`), so only Mistral's is known.
- **`--add-flags` in a compiled wrapper keeps the quotes.** The first try gave
  Electron `'--password-store=…'`, quotes and all, which it ignores without a
  word. `--add-flag` is right, and gimbal-nix's new check `deb-extra-flags`
  runs a real wrapper.

## Checked

- `cargo test --workspace` on private displays: 1,489 passed, 3 ignored. fmt,
  clippy, `cargo deny`, the release build and the Nix package build pass.
- `checks.rooms` (VM). gimbal-nix: `checks/apps.sh`, `deb-extra-flags`,
  `room-wrap`, `tar-app-build`, `trial-app`, `find-dbus`.
- Kyle's whole system built, not switched, with both halves (this one marked
  0.76.0): only Gimbal Manager and the two new units differ by name.
- Mistral's real address through gimbal-nix's list: 1.14.0 found, newer than
  1.13.0.
- **Vibe 1.13.0's own updater code**, in its own Electron, with the real 1.14.0
  `.deb`: handed over in all three modes, from a path with spaces and brackets.
  A file that isn't a `.deb` opened nothing.
- The real window on a private display: Vibe's feed (without the new list)
  gives an error, not "up to date"; the 1.14.0 preview opens after 5 to 6 s.
- Vibe's Electron with a throwaway keyring: `mango` alone gives `basic_text`;
  with the option `gnome_libsecret`, and a saved value reads back after a
  restart.
- A copy of Kyle's login entry was corrected; a second run changed nothing.

## Not checked

- Vibe itself, signed in, closed and opened again.
- An update installed from Vibe's own button through to the end.
- The two units in a real session.

## What Kyle checks after the release

1. Close Vibe, open it and sign in once. Close it and open it again: no sign-in.
2. `grep Exec ~/.config/autostart/ai.mistral.lechat.desktop.desktop` names
   `/run/current-system/sw/bin/le-chat-desktop`.
3. At Vibe's next update: the Library offers it, and Vibe's own "Restart and
   install" opens Gimbal Manager's preview. Vibe also shows its own "couldn't
   install" notice; that's expected.

## Known limits

- Mistral doesn't document the address of Vibe's feed. If it moves, Vibe's row
  says "Couldn't check for updates".
- With Vibe's room on, it needs the saved passwords allowed, or it forgets the
  sign-in again.
- A project's script that looks for `dpkg` inside such an app finds one, and
  then "command not found" when it runs it.
- Apps in compatibility mode aren't read for their own updater.
- A big `.deb` opens with nothing on screen for the first seconds.
