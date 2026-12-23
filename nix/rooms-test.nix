# SPDX-License-Identifier: GPL-3.0-or-later
# A NixOS VM test for rooms (gimbal-manager-prompts/M51-rooms.md) with the
# real parts: gimbal-room as a person, gimbald's watcher as root, the bus
# filter, a scope in the person's systemd, and SetRooms through polkit.
#   nix build .#checks.x86_64-linux.rooms
{ pkgs, gimbaldModule }:
let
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
in
pkgs.testers.runNixOSTest {
  name = "rooms";
  nodes.machine = { ... }: {
    imports = [ gimbaldModule ];
    services.gimbald.enable = true;
    users.users.ada = { isNormalUser = true; uid = 1000; linger = true; extraGroups = [ "wheel" ]; };
    users.users.bob = { isNormalUser = true; uid = 1001; };
    environment.systemPackages = [ pkgs.python3 pkgs.glib pkgs.util-linux ];
  };
  testScript = ''
    import datetime
    import json
    import time

    machine.wait_for_unit("multi-user.target")
    machine.wait_for_unit("gimbal-watcher.service")
    machine.wait_for_unit("user@1000.service")
    machine.wait_for_file("/run/user/1000/bus")

    def ada(cmd):
        env = "XDG_RUNTIME_DIR=/run/user/1000 DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus GIMBAL_ROOM_QUIET=1"
        return machine.succeed(f"cd /home/ada && runuser -u ada -- env HOME=/home/ada {env} bash -c {repr(cmd)} 2>&1")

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
  '';
}
