# M43: hold-for-accents asks the desktop's own Mango, not a test copy

Brief: `gimbal-manager-prompts/M43-accents-right-mango.md`. Built Dec 13,
2026 on top of 0.54.0 (`1394421`).

## The bug

`gimbal-accents`, Settings (`gm-system`'s `keyboard::mango_socket`) and
`gimbal-portal` each had a copy of the same helper: `MANGO_INSTANCE_SIGNATURE`,
else the **newest** `mango-*.sock`. User services and D-Bus-started programs
don't get the variable, so whenever a UI test's headless Mango was running,
they asked it. The journal of Dec 13 had 25 lines like
`gimbal-accents: a text field in io.github.kcanady21.GimbalManager.Test.Run…:
taking the keyboard` while Kyle typed in another app. gimbal-nix's
`gimbal-mirror` had the same idea in shell (the last socket alphabetically).

## What changed

- **`gm_core::mango`** (new): one rule for all of them.
  1. `MANGO_INSTANCE_SIGNATURE`, if set and not empty.
  2. The compositor at the other end of the Wayland socket (`SO_PEERCRED`
     through rustix, `net` feature added to the workspace's pinned rustix):
     `$XDG_RUNTIME_DIR/mango-<that pid>.sock`. If that file isn't a socket,
     the compositor isn't Mango: **no** Mango, rather than some other one.
  3. No Wayland socket to ask (no `WAYLAND_DISPLAY`): the only
     `mango-*.sock` if there's exactly one; with several, none.
  `socket()` reads the environment (connects to `WAYLAND_DISPLAY` briefly,
  a name in the runtime folder or a full path); `socket_for_connection(fd)`
  uses a connection the program already holds.
- **gimbal-accents**: finds the socket once at start from its own Wayland
  connection (the compositor can't change while that connection lives) and
  logs it: `gimbal-accents: Mango at mango-752489.sock`, or `no Mango found:
  apps unknown, only each field's kind counts`.
- **gm-system** `keyboard::mango_socket()` and **gimbal-portal** call
  `gm_core::mango::socket()`; their copies are gone.
- **`gimbal-client mango-socket`** (new): prints the socket, exit 1 with
  nothing printed when there's none. For shell scripts that run as user
  services.
- **gimbal-nix** `desktop/displays.nix` (`gimbal-mirror`): uses
  `gimbal-client mango-socket` from `config.services.gimbald.package` when
  the variable is unset. Committed locally in gimbal-nix; **it needs this
  Gimbal Manager release**: with 0.53.0/0.54.0's `gimbal-client` the command
  doesn't exist, the script leaves the variable unset and mmsg can't place
  the mirror window. Push it together with the input bump.

Why not a shell rule for `gimbal-mirror`: the desktop's Mango runs with
`cap_sys_nice` (H19), so its process isn't dumpable and `ss -xlp` shows no
owner for `wayland-0` or `mango-752489.sock` (a test Mango's sockets do show
their pid). `/proc/<pid>/environ` is unreadable for the same reason.
`SO_PEERCRED` is answered by the kernel, so it works.

Not built (the brief's task 5): importing `MANGO_INSTANCE_SIGNATURE` into
the systemd user environment from gimbal-session. It would help scripts
that call `mmsg` directly, but services started before the import, D-Bus
activations and tests would still need the rule above.

## Checks

Unit tests (`gm-core`, `mango::tests`), in a scratch runtime folder under
`/tmp/gimbal-m43-*`:

- `a_newer_stray_mango_never_wins_over_our_compositor`: the test listens on
  `wayland-test` (so it is the compositor), makes `mango-<own pid>.sock`,
  then a newer `mango-999999.sock` (asserted newer). The helper returns
  the test's own socket; the full-path `WAYLAND_DISPLAY` form too.
- `the_variable_wins_when_set` (an empty variable counts as unset),
  `a_compositor_that_isnt_mango_means_no_mango`,
  `without_wayland_only_a_single_socket_is_taken` (a plain file named
  `mango-*.sock` isn't counted), `no_wayland_socket_means_no_compositor`.

On Kyle's desktop, with a UI test's headless Mango running (pid 2759407,
`wayland-1`, the newer socket), the debug `gimbal-client mango-socket`:

```
with var:             /run/user/1000/mango-752489.sock
no var:               /run/user/1000/mango-752489.sock   (old rule: mango-2759407.sock)
no var, wayland-1:    /run/user/1000/mango-2759407.sock
no var, no wayland:   exit 1
```

Live check on private displays only: two headless Mangos
(`~/mango/build-local/mango`, `WLR_BACKENDS=headless MANGO_NO_SESSION=1`,
the test fixture config) in a scratch `XDG_RUNTIME_DIR`, A then B:

```
A pid=2796031 wayland=wayland-0; B pid=2796110 (newer)
11:29:39.172713890 mango-2796031.sock
11:29:39.835719171 mango-2796110.sock
--- gimbal-client mango-socket, WAYLAND_DISPLAY=wayland-0:
/tmp/gimbal-m43-live-tvF0pF/mango-2796031.sock
--- gimbal-accents on A for 2 s:
gimbal-accents: started
gimbal-accents: Mango at mango-2796031.sock
--- status file: running
pid 2796031 stopped
pid 2796110 stopped
```

No test Mango or `gtk4-broadwayd` left afterwards. Kyle's real
`gimbal-accents.status` was never touched (scratch runtime folder).

gimbal-nix: the `gimbal-mirror` unit builds from the edited tree (shellcheck
passes) and calls `…/gimbal-manager-0.53.0/bin/gimbal-client mango-socket`
until the input moves to this release.

`scripts/check.sh`: **all checks passed** on the second run (fmt, clippy
`-D warnings`, the tests on a private headless Mango, release build, `cargo
deny`). The first run had one failure, `searching_opens_the_page_at_the_setting`
("scrolled past it: 1121"), a Settings-search scroll check this change
doesn't touch: it ran over 60 s while another session's UI tests and my
builds loaded the machine, then passed 3 of 3 alone and in the full rerun.

## For Kyle after updating

- Run Gimbal Manager's UI tests (or anything that starts a test Mango) and
  type in a normal app meanwhile: `journalctl --user -u gimbal-accents`
  names that app, never `GimbalManager.Test.Run…`, and its start line says
  `Mango at mango-<the desktop Mango's pid>.sock`.
- Mirroring (Settings → Displays) still puts the mirror on the target
  screen.

## Released (Dec 13, 2026)

In **0.54.0** with M42 (Kyle: "Release M42 and M43 together"): tag
`v0.54.0` at `e59cdfc`; `scripts/check.sh` passed again on that commit.
gimbal-nix main=stable=`ef092aa`, so `gimbal-mirror`'s `gimbal-client
mango-socket` is there from this release on (not 0.55.0). Cache `4411387`.
