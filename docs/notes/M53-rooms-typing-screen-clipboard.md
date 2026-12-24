# M53: rooms: typing, screen and clipboard

Built Dec 23, 2026 from `gimbal-manager-prompts/M53-rooms-typing-screen-clipboard.md`.
This is a local, not released, change. S1's Mango (`5b378f4f`) and gimbal-nix
`af13cb1` were already released; this half works with an older Mango too.

## What changed

- `gm-system` now makes a Wayland security context for every On and Recording
  room start. The engine is `io.github.kcanady21.gimbal-room`; the app id is the
  room id, and the instance is `PID/on/WORDS` or `PID/recording/`. The app gets
  one marked socket, not the desktop's socket. The close pipe is passed to
  bubblewrap with `--sync-fd`, so the socket ends with the last program. A real
  socket that cannot be inspected fails an On start closed; Recording keeps its
  plain-socket fallback. The room scope also disables systemd-run's environment
  expansion, so the app's arguments stay verbatim.
- With an older Mango, On keeps the ordinary sockets and the page says what is
  still missing until the next login. If Mango offers the manager but rejects
  the context, On does not start; Recording keeps its old fallback.
- On rooms without `typing` cover `/dev/uinput` with a writable empty file and
  cover writable evdev keyboards with A and Enter with `/dev/null`. Joystick
  nodes and hidraw nodes stay. A controller connected after the start is not
  covered yet.
- `typing`, `screen` and `clipboard` are new per-app Allow words. The room
  dialog has **What its room blocks**, the questions, the log lines, and the
  words in **Turn on** and **What it's allowed**. Copy and paste need no
  advance Allow list.
- `mmsg watch rooms` runs beside a start when Mango's own IPC socket can be
  found before the room socket exists. Recording logs what it would have
  refused; On gets notices for a refused background clipboard read and for the
  writable `/dev/uinput` stand-in.
- The watcher now makes paths from its mount relative to the watched place,
  so caught and hidden-place log lines do not contain the home folder twice.
- M53 r1 (Dec 24): an empty `WAYLAND_DISPLAY` means `wayland-0`, and a plain
  file or directory where a display socket would be is treated as no Wayland
  display at all, so an On room never falls back to the plain sockets over a
  leftover file (F1). Recording binds a marked socket for an absolute desktop
  path over that path itself instead of creating a stray file in the real
  runtime folder, and `in_room()` uses the caller's runtime folder for Mango's
  IPC socket (F4). The unit test now also covers `/dev/uinput` with `typing`
  allowed (F3), and the VM test covers the desktop checks from the brief (F2).
- The room integration tests clear inherited Wayland/Mango session variables,
  and the `gm-ui` tests destroy the windows they opened (with GTK animations
  off) so leaked frame clocks, timers and file monitors do not starve later
  tests on the private display.

## Test environment

The plain flake check runs the original M51 watcher test without Mango.
Passing the optional `mango` package to `nix/rooms-test.nix` turns on the M53
desktop part, so `.#checks.x86_64-linux.rooms` still needs no `gimbal-mango`
flake input. The desktop VM runs S1's Mango through greetd as `ada` on QEMU's
plain VGA card (`bochs` DRM) with Mesa's llvmpipe (`LIBGL_ALWAYS_SOFTWARE=1`,
`GALLIUM_DRIVER=llvmpipe`, `WLR_RENDERER_ALLOW_SOFTWARE=1`), and Xwayland on
the same session. That gives a real enabled output, windows, focus, X11 and
`grim` screenshots (the pattern in gimbal-nix's `rolling-noctalia` check). The
VM's small Wayland/X11 clients (`m53key`, `m53ptr`, `m53lay`, `m53clip`,
`m53x11`) are compiled in Nix from `nix/rooms-test/*.c` with protocol XML from
the repo and nixpkgs' `wlr-protocols` and `wayland-protocols`; no prebuilt
host binaries are copied. The uinput probe opens `/dev/uinput` non-destructively
and issues one invalid ioctl; it never creates a virtual input device. The
focused terminal paste check runs `m53-term` in `foot` as `ada`, outside the
room. The VM never uses Kyle's rooms, input devices or desktop Mango.

## Checked so far

### `cargo test -p gm-system --test room_wayland -- --nocapture`

Verbatim output (the protocol errors are the intentional failed-commit cases):

```text
running 12 tests
Io error: Connection reset by peer (os error 104)
Io error: Connection reset by peer (os error 104)
gimbal-room: room Wayland: Mango didn't answer the room question: Backend error: Io error: Connection reset by peer (os error 104); using the plain socket
test an_unanswerable_socket_fails_closed_only_for_on ... ok
test mango_socket_comes_from_the_desktop_peer_not_a_stray ... ok
Protocol error 3 on object wp_security_context_v1@4: test refusal
test a_plain_file_or_directory_is_not_a_display ... ok
Protocol error 3 on object wp_security_context_v1@4: test refusal
test recording_binds_an_absolute_display_in_place ... ok
test context_words_and_close_pipe ... ok
test view_keeps_plain_socket_for_old_mango_but_not_without_wayland ... ok
test an_absolute_display_is_normalized_and_the_old_path_is_covered ... ok
Protocol error 3 on object wp_security_context_v1@4: test refusal
Protocol error 3 on object wp_security_context_v1@4: test refusal
gimbal-room: room Wayland: Mango didn't accept the room: Backend error: Protocol error 3 on object wp_security_context_v1@4: test refusal; using the plain socket
gimbal-room: room Wayland: Mango didn't accept the room: Backend error: Protocol error 3 on object wp_security_context_v1@4: test refusal; using the plain socket
test view_refuses_on_but_recording_falls_back_when_commit_fails ... ok
test older_no_wayland_and_failed_context_follow_the_table ... ok
test view_binds_the_marked_socket_in_on_and_recording ... ok
test an_empty_display_is_the_usual_one ... ok
test a_real_room_start_closes_its_socket_pipe ... ok

test result: ok. 12 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.23s
```

### `cargo test -p gm-system watcher_paths -- --nocapture`

```text
running 1 test
test room::tests::watcher_paths_are_relative_to_the_watched_place ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 110 filtered out; finished in 0.00s
```

### `cargo test -p gm-system --test room -- --nocapture`

```text
running 13 tests
test entries_an_app_wrote_name_the_installed_command ... ok
test keyboard_rule_hides_only_writable_letter_and_enter_keyboards ... ok
test uinput_is_the_real_one_with_typing_allowed ... ok
test a_locker_is_its_own_home_with_your_folders ... ok
test a_bad_app_gets_nothing_and_changes_nothing ... ok
test uinput_stand_in_is_writable_seen_and_never_creates_a_device ... ok
test a_bad_app_cant_swap_the_folders_around_a_protected_place ... ok
test the_bus_is_filtered_and_a_room_isnt_left_by_starting_another ... ok
test the_system_bus_hides_gimbald_and_flatpaks_helper ... ok
test what_starts_by_itself_is_caught_and_answered ... ok
test recording_blocks_nothing_off_is_plain_and_allow_opens_one_place ... ok
test mango_watch_filters_this_start_and_logs_recording ... ok
test an_apps_own_update_opens_in_gimbal_manager ... ok

test result: ok. 13 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 2.81s
```

### UI tests on a private display

```text
scripts/headless.sh cargo test -p gm-ui --bin gimbal-manager -- --test-threads=1 tests::desktop_events_appear_in_turn_on_and_notice_allow tests::an_older_mango_gets_one_plain_line tests::a_room_is_read_turned_on_and_answered tests::desktop_room_controls_and_questions tests::rooms_show_in_the_library_and_in_privacy
```

```text
running 5 tests
test tests::a_room_is_read_turned_on_and_answered ... ok
test tests::an_older_mango_gets_one_plain_line ... ok
test tests::desktop_events_appear_in_turn_on_and_notice_allow ... ok
test tests::desktop_room_controls_and_questions ... ok
test tests::rooms_show_in_the_library_and_in_privacy ... ok

test result: ok. 5 passed; 0 failed; 0 ignored; 0 measured; 378 filtered out; finished in 0.92s
```

### `scripts/check.sh`

```text
env -u OPENCODE_CONFIG -u DISPLAY RUST_TEST_THREADS=1 CARGO_BUILD_JOBS=2 nix-shell "$HOME/.claude/skills/gimbal-os/shells/rust-gtk.nix" --run 'scripts/check.sh'
```

Formatting, clippy with warnings denied, the workspace tests on a private
display, the release build and `cargo deny check` all passed. Relevant
verbatim output:

```text
==> cargo fmt --all --check
==> cargo clippy --workspace --all-targets -- -D warnings
==> cargo test --workspace
...
test result: ok. 382 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 265.32s
...
==> cargo build --workspace --release
==> cargo deny check
...
advisories ok, bans ok, licenses ok, sources ok
all checks passed
```

### VM rooms tests

The plain flake check (the M51 watcher test alone):

```text
nix build --no-link --no-write-lock-file .#checks.x86_64-linux.rooms
```

```text
vm-test-run-rooms> [18.81s] (finished: subtest: recording: nothing is blocked, and the watcher says what was opened, in 0.31 seconds)
vm-test-run-rooms> [23.10s] (finished: subtest: what others open isn't seen, in 4.29 seconds)
vm-test-run-rooms> [23.32s] (finished: subtest: the watcher takes only the caller's own mounts, in 0.22 seconds)
vm-test-run-rooms> [23.47s] (finished: subtest: only gimbald changes rooms, and it asks polkit, in 0.16 seconds)
vm-test-run-rooms> [24.60s] (finished: subtest: on: gimbald can't be reached, not even for what an admin does with no password, in 1.12 seconds)
vm-test-run-rooms> [30.63s] (finished: subtest: on: blocked, in a scope of its own, and pausable, in 6.03 seconds)
vm-test-run-rooms> [30.68s] test script finished in 30.68s
```

The full M53 desktop VM test, with S1's Mango package
(`/nix/store/x3743cnvgx9clky8bixr27anlnpd31gn-mango-nightly`):

```text
nix build --impure --no-link --no-write-lock-file --expr '
let
  repo = builtins.getFlake (toString (/. + "/home/kyle/Documents/03.) Code-Projects/gimbal-manager"));
  pkgs = repo.inputs.nixpkgs.legacyPackages.x86_64-linux;
in
import (repo.outPath + "/nix/rooms-test.nix") {
  inherit pkgs;
  gimbaldModule = repo.nixosModules.default;
  mango = "/nix/store/x3743cnvgx9clky8bixr27anlnpd31gn-mango-nightly";
}'
```

```text
vm-test-run-rooms> [32.74s] subtest: M53: rooms block typing, screen and clipboard in the real desktop VM
vm-test-run-rooms> M53 desktop: /run/user/1000/mango-858.sock wayland-0 :0
vm-test-run-rooms> [51.20s] (finished: subtest: M53: rooms block typing, screen and clipboard in the real desktop VM, in 18.46 seconds)
vm-test-run-rooms> [51.20s] (finished: run the VM test script, in 51.20 seconds)
vm-test-run-rooms> [51.28s] test script finished in 51.28s
```

That subtest covered a real enabled `bochs` output and `grim` capture outside
a room; On refusing virtual keyboard, virtual pointer, `grim`, background
`wl-paste` and `/dev/uinput` (open works, invalid ioctl fails with `ENOTTY`,
both logged as blocked); the three Allow words opening each ability; Recording
allowing and logging typing, screen and clipboard; layer-shell drawing in On;
copy from On to outside; and paste of an outside copy into an On room with a
focused Wayland window, an X11 window through Xwayland, and a program launched
from a focused terminal outside the room, with no desktop log line or notice.

## Known limits

- The VM's desktop check is opt-in because `mango` stays an optional argument;
  the plain flake check covers the watcher half only. Screen sharing through
  the xdg-desktop-portal prompt and PipeWire is not exercised in the VM (no
  portal/PipeWire session runs there), so it stays first on Kyle's live check.
- X11 apps can still watch and type into each other. There is no X server for
  each room. X11 and Wayland clipboard sharing still depends on which window
  has focus.
- An app can draw over other windows; that stays open by Kyle's decision.
  It can also take the focus with an invisible window or overlay and read the
  clipboard then, without a notice. The rule stops the usual background read,
  not an app deliberately taking the focus.
- An app can read the clipboard while it is in front, and can replace what is
  copied at any time. Copy and paste in the usual way need no Allow word.
- The accessibility bus stays open. The screenshot portal's remembered answer
  and what another app can do with a PipeWire screen-share stream were not
  changed here.
- Flatpak apps stay as they are today, with none of these room limits and
  nothing new on their pages.
- A controller plugged in after the app started is not covered. A udev rule
  could cover it for every app, but it could upset Steam and is not in M53.
- Recording does not note the `/dev/uinput` or controller-keyboard stand-ins;
  the existing watcher only takes folders the person owns. It does log the
  three Mango abilities.

## Kyle's live check after the release

Update, log out and in, then: Zoom or Brave shares the screen from an On room;
copy and paste both ways with text, formatting and a picture between a Craft
app, the browser and Gimbal Text; the same from Noctalia's clipboard history;
the Steam Controller works in a game that has a room; Claude Desktop starts
and works. Screen sharing through the usual portal prompt is the first item,
since the VM does not run the portal/PipeWire session.

## Released

Released Dec 24, 2026 as 0.77.0 (tag `b49c200`, gimbal-nix `8771750`, cache `c316bda`),
with the Library's copyable messages and the Maya update fix. On the tagged commit: fmt,
clippy, the release build and `cargo deny` pass; 1,510 tests pass, 3 ignored. The live
check above is still open.
