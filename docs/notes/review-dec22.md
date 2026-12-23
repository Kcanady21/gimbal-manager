# Fixes from the Dec 22 review

Kyle, Dec 22: "Build the fixes here", after a review of the Gimbal OS code. Built by Claude on
0.74.0. gimbal-manager only: the rooms' wrappers in gimbal-nix call this package's `gimbal-room`,
so they need only the input bump.

## The trial and the install sandbox (M50, P6b)

- **A tried app could get out of the sandbox.** The trial gave it the hidden screen's whole runtime
  folder, and that holds the socket Mango takes orders on. "Start this program" is one of them, and
  Mango runs outside the sandbox. **[observed]** before the fix: a stand-in app wrote a file
  outside. Now it gets the Wayland socket and nothing else of that folder.
- **An installer could write through Gimbal's own record.** The `record` folder is writable inside
  the sandbox, and Gimbal wrote its network files there and read others back, following links. What
  Gimbal writes now stays in a folder the sandbox never sees (`Work::watched`). What the sandbox
  writes is read only when it's a plain file, never through a link, up to a limit.
- **An installer could reach this computer's own services** (Maya, the assistant's address, a
  printer's page…): pasta turned the gateway's address into the host's loopback. `--no-map-gw`
  ends that.
- **Local connections were left out of the review.** Now they show, as "on your own network", and
  so does port 53 of anything that isn't one of the computer's own name servers. A local address
  alone isn't a warning sign.
- **Looking at a project folder ran its git settings.** `core.fsmonitor` in a downloaded folder's
  `.git/config` is a command, and `git status` runs it. Git now runs in a view of its own: nothing
  but the folder, read-only, no network, no home, and hooks and fsmonitor off.

## Rooms that are On (M51)

- **Folders above a protected place could be renamed**: move `~/.config/systemd` away, make a new
  one, and the real `systemd/user` is the app's to write. Each folder between the home and a
  protected place is now mounted over itself, which can't be renamed.
- **A protected folder that didn't exist could be made for real**: `~/.config/git`,
  `~/.config/fish` and eight more on Kyle's desktop. A room now makes them, empty, before it starts.
- **The system bus was open.** gimbald keeps app updates for the next system update without asking
  an admin for a password (M40's weekly run), and Flatpak's helper installs apps and adds remotes
  the same way. The room's bus filter now covers the system bus too and refuses both. NetworkManager,
  BlueZ, logind and the rest work as before. Recording rooms still block nothing.

## The rest

- **The assistant could overwrite an edit** made while its question waited. After the yes, the file
  is compared with what was shown; if it changed, nothing is written and the assistant is told to
  read it again.
- **The key that signs the package cache** (`~/.local/share/gimbal-cache`) is on the rooms' hidden
  list and the assistant's never-read list.

## Checked

- **[observed]** fmt, clippy, `cargo deny` and the release build pass. All tests pass on private
  headless Mangos: 1473 passed, 3 ignored. gm-ui ran in three parts side by side.
- **[observed]** `nix build .#checks.x86_64-linux.rooms`: the VM test, with a real polkit and
  gimbald and an admin user. New part: gimbald stages an update for that user outside the room and
  can't be reached from inside, by either bus address.
- **[observed]** With the old behaviour put back in a copy, the new trial, record, loopback, rename
  and system bus tests fail. The git test checks first that its trap works. The assistant's test
  wasn't run against the old code.
- **[observed]** Live, the release build on a private headless Mango with its own bus and home, and
  no way to the system bus: a folder with a trap in its git settings, whose installer called a
  server on the host's `127.0.0.1` and an address on the local network, and whose app went looking
  for Mango's order socket. The trap never ran, the server saw no request, nothing started outside,
  and the review listed "10.255.255.1:8080 · on your own network". Script and picture:
  `gimbal-manager-prompts/review-dec22-logs/`.

The sandbox tests skip themselves without pasta and strace, and the room tests need Gimbal's build
of xdg-dbus-proxy (`GIMBAL_DBUS_PROXY`).

## Limits

- An app outside a room, or in a Recording room, can still keep an update for the next system
  update without a password. That is M40's design.
- Apps on the apt bridge (ArtCraft Launcher) still reach gimbald from an On room: their installs go
  through it, with the password.
- A protected folder that is itself a link isn't held. **[observed]** None is on Kyle's desktop.
- **[read]** Mango offers every Wayland program its virtual keyboard, clipboard and screen copy, so
  a room app could type into another window. M51 listed it; only a change in Mango ends it.
- Not run: vendor .debs in an On room on Kyle's desktop.

## Released

**Released Dec 22, 2026 as 0.75.0** (Kyle: "Release them"), together with the other apps' review
fixes: Gimbal Manager 0.75.0 (`0eaea01`), Gimbal Files 0.5.1 (`5ad1c1d`), Gimbal Text 0.1.3
(`5032db3`). gimbal-nix main = stable = `1daf176`, cache `381e7ab` (15 paths, verified). On the
release commit: 1,473 tests passed, none failed; fmt, clippy, the release build and `cargo deny`
passed. Kyle's whole system was built before `stable` moved. The rooms VM test passed on
the tag too.
