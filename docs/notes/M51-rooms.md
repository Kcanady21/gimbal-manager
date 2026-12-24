# M51: rooms, first version

Built Dec 21, 2026 by Claude (Kyle: "Build M51"; the brief's five choices at
their defaults, one exception below) from `gimbal-manager-prompts/M51-rooms.md`.
Two repos: gimbal-manager and gimbal-nix (the wrappers).

**Released Dec 21, 2026 as 0.73.0** (Kyle: "Release M51"): tag `8b3762d`,
gimbal-nix main = stable = `c14412b`, cache `407de3d`. Before the tag Kyle's
whole system was built: all his .debs and Strata came out wrapped, and
WordCraft and `craft-ai-mcp --stdio` ran in rooms from those packages.

## Step 0: what worked

- **fanotify mount marks work across bubblewrap.** Root takes the room's
  folders as open directories from the launcher over a socket and marks them
  through `/proc/self/fd/N`. Only the room's own mounts are marked, so the
  same folder opened outside the room makes no event. The launcher must wait
  until bubblewrap has built the view, or it hands over the wrong mounts.
- **The D-Bus filter** is a small patch to xdg-dbus-proxy
  (`nix/xdg-dbus-proxy-open.patch`): `--open` (everything allowed),
  `--refuse=NAME`, `--watch-only`. It logs what it refused or saw.
- Electron, Chromium's own sandbox, FHS-mode apps and AppImages run in a room.

## What's there

- gm-core: `rooms` (modes, `rooms.json`, the hide list from `protected`, what
  is caught, the words), `lockers` (launchers, tools and their NixOS packages).
- gm-system: `room` + `gimbal-room run APP -- PROGRAM` (the view, the bus
  filter, a scope per app in `app-graphical-rooms.slice`, notices, the log, caught
  files); `sandbox` installs, updates and removes lockers.
- gimbald: `watch` (`gimbald watch`, `gimbal-watcher.service`), `rooms`
  (`SetRooms`, password every time, no rebuild; Remove forgets the room).
- gm-ui: `room_ui` (an app's room, Library marks, Settings → Privacy → Rooms,
  `--room APP`), the review's "Keep it in a folder of its own" and tools.
- gimbal-nix: `lib/room.nix` wraps .debs, AppImages and flake apps, so apps
  already installed get a room at the next update without a reinstall.

An app's folder is `~/.local/share/gimbal/rooms/<app>` (log, state, caught
files, and `home` for a command app). It is in an export like the rest of the
home folder.

## Different from the brief

- **Apps that run your commands start Off** (`rooms::RUNS_COMMANDS`: Claude
  Desktop, VS Code, Cursor, Warp, RStudio, OpenCode and others). `sudo` can't
  work in any room, Recording included, because bubblewrap turns off
  privilege changes. They can be turned on by hand, and "On" as the default
  covers them too.
- **A command app that looks for your keys isn't reported.** Its folder has
  no `.ssh` at all (Part E2), so there is nothing to open. M50's trial does
  report it, before the install.

## Checked

- Every test in the workspace; gm-ui's in four parts, each on a private Mango.
- `nix/rooms-test.nix`, a VM with the real watcher as root: recording logs
  and blocks nothing; other programs' opens aren't seen; the watcher takes
  only the caller's own mounts; `SetRooms` needs the password and the file is
  root's; On blocks; pause and resume.
- Live on a private display with a scratch home: a made-up bad app in an On
  room (SSH key blocked and logged, the keyring refused and logged, its
  autostart file caught); a made-up PengVIn installed into its own folder,
  its command and menu entry run from it, the real home and `.bashrc`
  untouched; run from `~/.config` it says it can't see that folder.
- Real apps in rooms on private displays: Discord, Signal, Brave Origin,
  Spotify, Orca, Strata, PDFCraft (FHS), ArtCraft Launcher.

## Not checked

- The brief's build-VM run of the 29 vendor .debs in On mode, and the real
  PengVIn installer (no build-VM testing since Dec 10).
- Notices on Kyle's own desktop, and the password question for SetRooms there.

## Known limits

- X11 apps can still see and type into each other. With S1's Mango and M53,
  an On room's Wayland app gets a marked socket: the usual typing, screen and
  background-clipboard routes are refused, and `/dev/uinput` plus writable
  controller keyboards present at start are covered. A controller plugged in
  later is not covered. Copy and paste still work; an app can read the
  clipboard while it is in front or replace it. A room doesn't limit camera,
  microphone or network.
- `sudo` and `pkexec` don't work in a room.
- Only opening a folder is seen, not asking whether it exists.
- An autostart asked for through the Background portal isn't caught here.
- In a room, replacing `mimeapps.list` by rename fails (it's a bind).
- A .deb names itself: one calling itself `code` starts Off.
- NixOS packages, Steam and translated packages stay outside rooms.
