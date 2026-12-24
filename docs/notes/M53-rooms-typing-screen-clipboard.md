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

## Test environment

The VM uses a private S1 Mango on the headless backend, a 2D virtio GPU and
Mesa's llvmpipe. It never uses Kyle's rooms, input devices or desktop Mango.
The uinput integration test uses a regular file at a scratch target and an
invalid ioctl; it never creates a device. This QEMU's GPU cannot allocate a
headless output, so the VM checks screen visibility through Mango's registry
filter (`s1/globals`) and briefly runs `regress/toplevels list` in Recording
to bind the foreign-toplevel managers Mango counts as screen use. It does not
claim a captured frame. Actual screen capture and portal sharing remain in
Kyle's live check.

## Checked so far

### `cargo test -p gm-system --test room_wayland -- --nocapture`

Verbatim output (the protocol errors are the intentional failed-commit cases):

```text
running 9 tests
test a_real_room_start_closes_its_socket_pipe ... ok
test an_absolute_display_is_normalized_and_the_old_path_is_covered ... ok
test an_unanswerable_socket_fails_closed_only_for_on ... Io error: Broken pipe (os error 32)
Io error: Broken pipe (os error 32)
gimbal-room: room Wayland: Mango didn't answer the room question: Backend error: Io error: Broken pipe (os error 32); using the plain socket
ok
test context_words_and_close_pipe ... ok
test mango_socket_comes_from_the_desktop_peer_not_a_stray ... ok
test older_no_wayland_and_failed_context_follow_the_table ... Protocol error 3 on object wp_security_context_v1@4: test refusal
Protocol error 3 on object wp_security_context_v1@4: test refusal
gimbal-room: room Wayland: Mango didn't accept the room: Backend error: Protocol error 3 on object wp_security_context_v1@4: test refusal; using the plain socket
ok
test view_binds_the_marked_socket_in_on_and_recording ... ok
test view_keeps_plain_socket_for_old_mango_but_not_without_wayland ... ok
test view_refuses_on_but_recording_falls_back_when_commit_fails ... Protocol error 3 on object wp_security_context_v1@4: test refusal
Protocol error 3 on object wp_security_context_v1@4: test refusal
gimbal-room: room Wayland: Mango didn't accept the room: Backend error: Protocol error 3 on object wp_security_context_v1@4: test refusal; using the plain socket
ok

test result: ok. 9 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.38s
```

### `cargo test -p gm-system watcher_paths -- --nocapture`

```text
running 1 test
test room::tests::watcher_paths_are_relative_to_the_watched_place ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 110 filtered out; finished in 0.00s
```

### `cargo test -p gm-system --test room -- --nocapture`

```text
running 12 tests
test entries_an_app_wrote_name_the_installed_command ... ok
test keyboard_rule_hides_only_writable_letter_and_enter_keyboards ... ok
test a_locker_is_its_own_home_with_your_folders ... ok
test uinput_stand_in_is_writable_seen_and_never_creates_a_device ... ok
test a_bad_app_gets_nothing_and_changes_nothing ... ok
test a_bad_app_cant_swap_the_folders_around_a_protected_place ... ok
test the_bus_is_filtered_and_a_room_isnt_left_by_starting_another ... ok
test the_system_bus_hides_gimbald_and_flatpaks_helper ... ok
test what_starts_by_itself_is_caught_and_answered ... ok
test recording_blocks_nothing_off_is_plain_and_allow_opens_one_place ... ok
test mango_watch_filters_this_start_and_logs_recording ... ok
test an_apps_own_update_opens_in_gimbal_manager ... ok

test result: ok. 12 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 2.94s
```

### UI tests on a private display

```text
running 1 test
test tests::desktop_events_appear_in_turn_on_and_notice_allow ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 382 filtered out; finished in 0.33s
```

```text
running 1 test
test tests::an_older_mango_gets_one_plain_line ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 382 filtered out; finished in 0.30s
```

```text
running 3 tests
test tests::a_room_is_read_turned_on_and_answered ... ok
test tests::desktop_room_controls_and_questions ... ok
test tests::rooms_show_in_the_library_and_in_privacy ... ok

test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 380 filtered out; finished in 0.75s
```

### `scripts/check.sh`

```text
env -u OPENCODE_CONFIG -u DISPLAY RUST_TEST_THREADS=1 CARGO_BUILD_JOBS=2 nix-shell "$HOME/.claude/skills/gimbal-os/shells/rust-gtk.nix" --run 'scripts/check.sh'
```

Formatting, clippy with warnings denied, the workspace tests on a private
display, and the release build all passed. Relevant verbatim output:

```text
test result: ok. 382 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 808.56s
...
advisories ok, bans ok, licenses ok, sources ok
all checks passed
```

### VM rooms test

```text
nix build --impure --no-link --no-write-lock-file --expr 'import /tmp/opencode/rooms-s1.nix'
```

The M53 subtest covered On, Recording, all three Allow words, and an app's own
copy/paste. Relevant verbatim output from the successful run:

```text
[34.99s] (finished: subtest: M53: Mango marks a real room and reports the three abilities, in 4.26 seconds)
[35.08s] test script finished in 35.08s
```

## Known limits

- The VM's headless output stays disabled with this QEMU GPU. Its screen check
  is the registry filter plus a foreign-toplevel resource-use report, not a
  captured frame; this is a test-environment limit, not a room limit.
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
and works. Screen sharing through the usual portal prompt is the first item
if the VM could not run it.
