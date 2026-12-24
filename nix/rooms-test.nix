# SPDX-License-Identifier: GPL-3.0-or-later
# A NixOS VM test for rooms (gimbal-manager-prompts/M51-rooms.md) with the
# real parts: gimbal-room as a person, gimbald's watcher as root, the bus
# filter, a scope in the person's systemd, and SetRooms through polkit.
#   nix build .#checks.x86_64-linux.rooms
# M53's desktop part also takes `mango` (S1's package) and `wmtest` (the
# test-client directory); without them the original watcher test runs alone.
{ pkgs, gimbaldModule, mango ? null, wmtest ? null }:
let
  inherit (pkgs) lib;
  # The desktop part is opt-in so the original watcher test remains usable
  # on its own. Pass S1's mango package and the wmtest directory for M53.
  desktop = mango != null && wmtest != null;
  tools = if desktop then pkgs.runCommand "room-wmtest" { } ''
    mkdir -p $out/bin
    cp -a ${wmtest}/. $out/bin/
  '' else null;
  desktopPackages = if desktop then [
    mango
    tools
    pkgs.wayland
    pkgs.wl-clipboard
    pkgs.gtk4
    (pkgs.python3.withPackages (ps: [ ps.pygobject3 ]))
  ] else [ ];
  # Asks the watcher about folders that aren't a room's.
  ask = pkgs.writeText "ask.py" ''
    import os, socket, sys
    s = socket.socket(socket.AF_UNIX)
    s.connect("/run/gimbal-watcher/socket")
    s.settimeout(5)
    fds = [os.open(p, os.O_PATH) for p in sys.argv[1:]]
    socket.send_fds(s, [b"watch\n"], fds)
    print("answer", s.recv(10))
  '';
  desktopTest = lib.optionalString desktop ''
    with subtest("M53: Mango marks a real room and reports the three abilities"):
        machine.succeed("echo 'monitor_rule=name:HEADLESS-1,width:1280,height:720,refresh:60' > /tmp/m53-empty.conf")
        # runuser -u does not initialize supplementary groups; the private
        # compositor needs render and video for its software render node.
        machine.succeed("setpriv --reuid=ada --regid=users --groups=render,video env HOME=/home/ada XDG_RUNTIME_DIR=/run/user/1000 WLR_BACKENDS=headless WLR_HEADLESS_OUTPUTS=1 WLR_RENDERER=gles2 LIBGL_ALWAYS_SOFTWARE=1 GALLIUM_DRIVER=llvmpipe EGL_PLATFORM=surfaceless WLR_RENDERER_ALLOW_SOFTWARE=1 MANGO_NO_SESSION=1 GSK_RENDERER=cairo setsid /run/current-system/sw/bin/mango -d -c /tmp/m53-empty.conf >/tmp/m53-mango.log 2>&1 < /dev/null &")
        machine.wait_until_succeeds("ls /run/user/1000/mango-*.sock", timeout=datetime.timedelta(seconds=30))
        mango_sock = machine.succeed("ls /run/user/1000/mango-*.sock | head -1").strip()
        machine.wait_until_succeeds('for p in /run/user/1000/wayland-*; do [ -S "$p" ] && exit 0; done; exit 1', timeout=datetime.timedelta(seconds=30))
        wayland_path = machine.succeed('for p in /run/user/1000/wayland-*; do [ -S "$p" ] && echo "$p"; done | head -1 || true').strip()
        wayland_name = wayland_path.rsplit("/", 1)[-1]
        def desktop(cmd):
            return ada(f"export WAYLAND_DISPLAY={wayland_name} MANGO_INSTANCE_SIGNATURE={mango_sock}; {cmd}")
        def set_rooms(changes):
            call = "gdbus call --system --dest io.github.kcanady21.Gimbal1 --object-path /io/github/kcanady21/Gimbal1 --method io.github.kcanady21.Gimbal1.SetRooms"
            machine.succeed(f"{call} '{json.dumps(changes)}'")
        # This QEMU's 2D virtio GPU cannot allocate a headless output. Check
        # the registry directly for screen; wmtest key and wl-paste exercise
        # the actual typing and clipboard requests.
        plain_globals = desktop("/run/current-system/sw/bin/s1/globals").splitlines()
        assert "zwlr_screencopy_manager_v1" in plain_globals, plain_globals
        assert "zwp_virtual_keyboard_manager_v1" in plain_globals, plain_globals
        set_rooms([{"do":"mode","app":"app","mode":"on"}])
        desktop("echo m53-secret | timeout -k 2 10 wl-copy >/dev/null 2>&1")
        out = desktop("gimbal-room run app -- sh -c 'timeout 10 wmtest key 30 >/tmp/m53-key.out 2>&1; echo key=$?; timeout 3 wl-paste -n >/tmp/m53-paste.out 2>&1; echo paste=$?; /run/current-system/sw/bin/s1/globals >/tmp/m53-on-globals'")
        assert "key=1" in out, out
        assert "no virtual keyboard" in machine.succeed("cat /tmp/m53-key.out")
        on_globals = machine.succeed("cat /tmp/m53-on-globals").splitlines()
        assert "zwlr_screencopy_manager_v1" not in on_globals, on_globals
        assert "zwp_virtual_keyboard_manager_v1" not in on_globals, on_globals
        machine.succeed("test ! -s /tmp/m53-paste.out")
        got = machine.succeed(f"cat {room_log}")
        assert '"kind":"desktop","what":"clipboard","blocked":true' in got, got

        # Binding the foreign-toplevel managers is enough for Mango's screen
        # usage report; no frame or active output is needed.
        set_rooms([{"do":"mode","app":"app","mode":"recording"}])
        out = desktop("gimbal-room run app -- sh -c 'timeout 10 wmtest key 30 >/tmp/m53-rec-key.out 2>&1; echo key=$?; timeout 3 wl-paste -n >/tmp/m53-rec-paste.out 2>&1; echo paste=$?; timeout 3 /run/current-system/sw/bin/regress/toplevels list >/tmp/m53-usage.out 2>&1 || true; /run/current-system/sw/bin/s1/globals >/tmp/m53-rec-globals'")
        assert "key=0" in out, out
        assert "m53-secret" in machine.succeed("cat /tmp/m53-rec-paste.out")
        rec_globals = machine.succeed("cat /tmp/m53-rec-globals").splitlines()
        assert "zwlr_screencopy_manager_v1" in rec_globals, rec_globals
        assert "zwp_virtual_keyboard_manager_v1" in rec_globals, rec_globals
        got = machine.succeed(f"cat {room_log}")
        for word in ["typing", "screen", "clipboard"]:
            assert f'"kind":"desktop","what":"{word}","blocked":false' in got, got

        set_rooms([
            {"do":"mode","app":"app","mode":"on"},
            {"do":"allow","app":"app","what":"typing"},
            {"do":"allow","app":"app","what":"screen"},
            {"do":"allow","app":"app","what":"clipboard"},
        ])
        out = desktop("gimbal-room run app -- sh -c 'timeout 10 wmtest key 30 >/tmp/m53-allow-key.out 2>&1; echo key=$?; timeout 3 wl-paste -n >/tmp/m53-allow-paste.out 2>&1; echo paste=$?; /run/current-system/sw/bin/s1/globals >/tmp/m53-allow-globals'")
        assert "key=0" in out, out
        assert "m53-secret" in machine.succeed("cat /tmp/m53-allow-paste.out")
        allow_globals = machine.succeed("cat /tmp/m53-allow-globals").splitlines()
        assert "zwlr_screencopy_manager_v1" in allow_globals, allow_globals
        assert "zwp_virtual_keyboard_manager_v1" in allow_globals, allow_globals

        set_rooms([{"do":"mode","app":"copy","mode":"on"}])
        out = desktop("gimbal-room run copy -- sh -c 'echo own-copy | wl-copy -f >/dev/null 2>&1 & c=$!; sleep 0.5; timeout 3 wl-paste -n; kill $c; wait $c 2>/dev/null || true'")
        assert "own-copy" in out, out
        copy_log = "/home/ada/.local/share/gimbal/rooms/copy/log.jsonl"
        got = machine.succeed(f"cat {copy_log} 2>/dev/null || true")
        assert '"kind":"desktop"' not in got, got
  '';
in
pkgs.testers.runNixOSTest {
  name = "rooms";
  nodes.machine = { ... }: {
    imports = [ gimbaldModule ];
    services.gimbald.enable = true;
    users.users.ada = { isNormalUser = true; uid = 1000; linger = true; extraGroups = [ "wheel" "render" "video" ]; };
    users.users.bob = { isNormalUser = true; uid = 1001; };
    # Mango's GLES renderer needs a render node even on the headless backend.
    # A plain 2D virtio GPU supplies one; Mesa renders it with llvmpipe.
    virtualisation.graphics = false;
    virtualisation.qemu.options = [ "-device virtio-gpu-pci" ];
    boot.kernelModules = [ "virtio_gpu" ];
    hardware.graphics.enable = desktop;
    environment.systemPackages = [ pkgs.python3 pkgs.glib pkgs.util-linux ] ++ desktopPackages;
  };
  testScript = ''
    import datetime
    import json
    import shlex
    import time

    machine.wait_for_unit("multi-user.target")
    machine.wait_for_unit("gimbal-watcher.service")
    machine.wait_for_unit("user@1000.service")
    machine.wait_for_file("/run/user/1000/bus")

    def ada(cmd):
        env = "XDG_RUNTIME_DIR=/run/user/1000 DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus GIMBAL_ROOM_QUIET=1"
        return machine.succeed(f"cd /home/ada && runuser -u ada -- env -u GIMBAL_ROOM -u GIMBAL_SANDBOX -u WAYLAND_SOCKET HOME=/home/ada {env} bash -c {shlex.quote(cmd)} 2>&1")

    room_log = "/home/ada/.local/share/gimbal/rooms/app/log.jsonl"
    ada("mkdir -m700 ~/.ssh; echo SECRET > ~/.ssh/id_rsa; echo h > ~/.ssh/known_hosts; mkdir -p ~/.config/autostart ~/.aws; echo a > ~/.aws/credentials")

    with subtest("recording: nothing is blocked, and the watcher says what was opened"):
        out = ada("gimbal-room run app -- sh -c 'cat ~/.ssh/known_hosts ~/.ssh/id_rsa; echo x > ~/.config/autostart/app.desktop'")
        assert "SECRET" in out, out
        got = machine.succeed(f"cat {room_log}")
        assert '"what":".ssh"' in got and '"blocked":false' in got, got
        assert '"kind":"caught","what":".config/autostart/app.desktop"' in got, got
        machine.succeed("test -e /home/ada/.config/autostart/app.desktop")

    with subtest("what others open isn't seen"):
        ada("gimbal-room run app -- sleep 4 & sleep 2; cat ~/.aws/credentials; wait")
        assert ".aws" not in machine.succeed(f"cat {room_log}")

    with subtest("the watcher takes only the caller's own mounts"):
        for who, what in [("bob", "/"), ("bob", "/home/ada"), ("bob", "/home/bob"), ("ada", "/home/ada/.ssh")]:
            out = machine.succeed(f"runuser -u {who} -- python3 ${ask} {what} 2>&1 || true")
            assert "answer b'''" in out, f"{who} {what}: {out}"

    with subtest("only gimbald changes rooms, and it asks polkit"):
        call = "gdbus call --system --dest io.github.kcanady21.Gimbal1 --object-path /io/github/kcanady21/Gimbal1 --method io.github.kcanady21.Gimbal1.SetRooms"
        on = """'[{"do":"mode","app":"app","mode":"on"}]'"""
        out = machine.fail(f"runuser -u ada -- {call} {on} 2>&1")
        assert "Not allowed" in out, out
        machine.fail("test -e /var/lib/gimbal/rooms.json")
        machine.succeed(f"{call} {on}")
        machine.wait_until_succeeds("grep -q on /var/lib/gimbal/rooms.json", timeout=datetime.timedelta(seconds=20))
        machine.fail("runuser -u ada -- sh -c 'echo x > /var/lib/gimbal/rooms.json'")
        assert "644 root" in machine.succeed("stat -c '%a %U' /var/lib/gimbal/rooms.json")

    with subtest("on: gimbald can't be reached, not even for what an admin does with no password"):
        stage = "gdbus call --system --timeout 20 --dest io.github.kcanady21.Gimbal1 --object-path /io/github/kcanady21/Gimbal1 --method io.github.kcanady21.Gimbal1.StageFlakes"
        out = ada(f"{stage} '[]' || true")
        assert "Not allowed" not in out and "Unknown" not in out, out
        for address in ["", "DBUS_SYSTEM_BUS_ADDRESS=unix:path=/run/dbus/system_bus_socket "]:
            out = ada(f"gimbal-room run app -- env {address}{stage} '[]' || true")
            assert "ServiceUnknown" in out, out
        out = ada("gimbal-room run app -- gdbus call --system --dest org.freedesktop.login1 --object-path /org/freedesktop/login1 --method org.freedesktop.login1.Manager.CanReboot")
        assert "('" in out, out
        got = machine.succeed(f"cat {room_log}")
        assert '"what":"io.github.kcanady21"' in got, got

    with subtest("on: blocked, in a scope of its own, and pausable"):
        out = ada("gimbal-room run app -- sh -c 'cat ~/.ssh/id_rsa; systemctl --user list-units; systemd-run --user touch /tmp/escaped; ls /run/user/1000; true'")
        assert "SECRET" not in out, out
        machine.fail("test -e /tmp/escaped")
        seen = ada("gimbal-room run app -- ls /run/user/1000").split()
        assert "bus" in seen and "systemd" not in seen, seen
        lines = [json.loads(x) for x in machine.succeed(f"cat {room_log}").splitlines()]
        assert any(x["what"] == ".ssh" and x["blocked"] for x in lines), lines
        ada("(gimbal-room run app -- sh -c 'while :; do date +%s%N > ~/Documents-tick; sleep 0.1; done' >/dev/null 2>&1 &) ; sleep 2; systemctl --user is-active app-graphical-rooms.slice; systemctl --user list-units --plain | grep gimbal-room-app-")
        ada("gimbal-room pause")
        def tick(): return machine.succeed("cat /home/ada/.local/share/gimbal/rooms/app/top/Documents-tick")
        time.sleep(1); a = tick(); time.sleep(1)
        assert a == tick(), "paused"
        ada("gimbal-room resume"); time.sleep(1)
        assert a != tick(), "resumed"
        ada("systemctl --user stop app-graphical-rooms.slice")
    ${desktopTest}
  '';
}
