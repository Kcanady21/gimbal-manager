# SPDX-License-Identifier: GPL-3.0-or-later
# A NixOS VM test for rooms (gimbal-manager-prompts/M51-rooms.md) with the
# real parts: gimbal-room as a person, gimbald's watcher as root, the bus
# filter, a scope in the person's systemd, and SetRooms through polkit.
#   nix build .#checks.x86_64-linux.rooms
# M53's desktop part is opt-in: pass `mango` (S1's package) to run a real
# Mango session on QEMU's plain VGA DRM output and test typing, screen,
# clipboard, /dev/uinput, layer surfaces and focused paste there. Without
# `mango` the original watcher test runs alone.
{ pkgs, gimbaldModule, mango ? null }:
let
  inherit (pkgs) lib;
  desktop = mango != null;

  # The small Wayland/X11 clients for M53's desktop checks, built from the
  # protocol XML in the repo and nixpkgs (never a prebuilt host binary).
  vkbXml = ./rooms-test/virtual-keyboard-unstable-v1.xml;
  vptrXml = "${pkgs.wlr-protocols}/share/wlr-protocols/unstable/wlr-virtual-pointer-unstable-v1.xml";
  layXml = "${pkgs.wlr-protocols}/share/wlr-protocols/unstable/wlr-layer-shell-unstable-v1.xml";
  xdgXml = "${pkgs.wayland-protocols}/share/wayland-protocols/stable/xdg-shell/xdg-shell.xml";
  clients = pkgs.stdenv.mkDerivation {
    pname = "m53-room-clients";
    version = "1";
    src = lib.cleanSource ./rooms-test;
    nativeBuildInputs = [ pkgs.wayland-scanner pkgs.pkg-config ];
    buildInputs = [ pkgs.wayland pkgs.libx11 ];
    buildPhase = ''
      runHook preBuild
      mkdir -p proto
      wayland-scanner client-header ${vkbXml} proto/virtual-keyboard-unstable-v1.h
      wayland-scanner private-code ${vkbXml} proto/virtual-keyboard-unstable-v1.c
      wayland-scanner client-header ${vptrXml} proto/wlr-virtual-pointer-unstable-v1.h
      wayland-scanner private-code ${vptrXml} proto/wlr-virtual-pointer-unstable-v1.c
      wayland-scanner client-header ${layXml} proto/wlr-layer-shell-unstable-v1.h
      wayland-scanner private-code ${layXml} proto/wlr-layer-shell-unstable-v1.c
      wayland-scanner client-header ${xdgXml} proto/xdg-shell.h
      wayland-scanner private-code ${xdgXml} proto/xdg-shell.c
      cflags=$(pkg-config --cflags wayland-client x11)
      libs_wl=$(pkg-config --libs wayland-client)
      libs_x11=$(pkg-config --libs x11)
      $CC -O2 -Wall -Wextra -Iproto $cflags m53key.c proto/virtual-keyboard-unstable-v1.c -o m53key $libs_wl
      $CC -O2 -Wall -Wextra -Iproto $cflags m53ptr.c proto/wlr-virtual-pointer-unstable-v1.c -o m53ptr $libs_wl
      $CC -O2 -Wall -Wextra -Iproto $cflags m53lay.c proto/wlr-layer-shell-unstable-v1.c proto/xdg-shell.c -o m53lay $libs_wl
      $CC -O2 -Wall -Wextra -Iproto $cflags m53clip.c proto/xdg-shell.c -o m53clip $libs_wl
      $CC -O2 -Wall -Wextra -Iproto $cflags m53x11.c -o m53x11 $libs_x11
      runHook postBuild
    '';
    installPhase = ''
      runHook preInstall
      mkdir -p $out/bin
      install -m755 m53key m53ptr m53lay m53clip m53x11 $out/bin/
      runHook postInstall
    '';
  };

  # The desktop Mango session: QEMU's plain VGA card (bochs DRM) with Mesa's
  # llvmpipe, as gimbal-nix's rolling-noctalia check does. A real greetd/PAM
  # tty session gives ada the logind seat; Xwayland starts on the same socket.
  mangoSession = pkgs.writeShellScript "rooms-mango-session" ''
    export LIBGL_ALWAYS_SOFTWARE=1
    export GALLIUM_DRIVER=llvmpipe
    export WLR_RENDERER_ALLOW_SOFTWARE=1
    export WLR_XWAYLAND=${pkgs.xwayland}/bin/Xwayland
    export XDG_RUNTIME_DIR=/run/user/1000
    export XDG_SESSION_TYPE=wayland
    mkdir -p /tmp/.X11-unix
    chmod 1777 /tmp/.X11-unix 2>/dev/null || true
    : > /tmp/m53-empty.conf
    echo $$ > /tmp/m53-mango.pid
    exec ${mango}/bin/mango -d -c /tmp/m53-empty.conf > /tmp/m53-mango.log 2>&1
  '';

  # Opens /dev/uinput, never creates a device: one invalid ioctl. On mode
  # without typing gives the writable empty stand-in (a regular file, ENOTTY);
  # typing allowed shows the real character device.
  uinputProbe = pkgs.writeScriptBin "m53-uinput-probe" ''
    #!${pkgs.python3}/bin/python3
    import errno, fcntl, os, stat, sys
    p = "/dev/uinput"
    s = os.stat(p)
    print("char", int(stat.S_ISCHR(s.st_mode)))
    try:
        f = os.open(p, os.O_RDWR | os.O_NONBLOCK)
    except OSError as e:
        print("open-error", e.errno, errno.errorcode.get(e.errno, str(e.errno)))
        sys.exit(1)
    print("open-ok")
    try:
        fcntl.ioctl(f, 0xdead, 0)
        print("ioctl-ok")
    except OSError as e:
        print("ioctl-error", e.errno, errno.errorcode.get(e.errno, str(e.errno)))
    os.close(f)
  '';

  # A real terminal's command for the focused-paste check: wait until the test
  # confirms the terminal window is in front, then read the clipboard from a
  # gimbal-room command started inside this terminal.
  termScript = pkgs.writeShellScriptBin "m53-term" ''
    while [ ! -e /tmp/m53-term-go ]; do sleep 0.1; done
    gimbal-room run termfront -- sh -c 'timeout 3 wl-paste -n > /tmp/m53-term-clip.out 2>/dev/null; echo rc=$? >> /tmp/m53-term-clip.out; sleep 0.5'
    sleep 1
    touch /tmp/m53-term-done
  '';

  desktopPackages = if desktop then [
    mango
    clients
    uinputProbe
    termScript
    pkgs.wayland
    pkgs.wl-clipboard
    pkgs.grim
    pkgs.xwayland
    pkgs.foot
    pkgs.mesa
    pkgs.libgbm
    pkgs.file
  ] else [ ];

  desktopModule = {
    services.dbus.enable = true;
    services.greetd = {
      enable = true;
      restart = false;
      settings = {
        default_session = {
          command = "${pkgs.bash}/bin/bash -lc 'sleep infinity'";
          user = "greeter";
        };
        initial_session = {
          command = "${mangoSession}";
          user = "ada";
        };
      };
    };
    hardware.graphics.enable = true;
    fonts.packages = [ pkgs.dejavu_fonts ];
    boot.kernelModules = [ "uinput" ];
    services.udev.extraRules = ''KERNEL=="uinput", MODE="0666"'';
  };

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

  desktopWait = lib.optionalString desktop ''
    machine.wait_until_succeeds("ls /run/user/1000/mango-*.sock >/dev/null", timeout=datetime.timedelta(seconds=30))
    machine.wait_until_succeeds("for p in /run/user/1000/wayland-*; do [ -S \"$p\" ] && exit 0; done; exit 1", timeout=datetime.timedelta(seconds=30))
    machine.wait_until_succeeds("ls /tmp/.X11-unix/X* >/dev/null 2>&1", timeout=datetime.timedelta(seconds=30))
  '';

  desktopTest = lib.optionalString desktop ''
    with subtest("M53: rooms block typing, screen and clipboard in the real desktop VM"):
        mango_sock = machine.succeed("ls /run/user/1000/mango-*.sock | head -1").strip()
        wayland_name = machine.succeed("ls /run/user/1000 | grep -E '^wayland-[0-9]+$' | head -1").strip()
        x11_sock = machine.succeed("ls /tmp/.X11-unix | grep -E '^X[0-9]+$' | head -1").strip()
        xdisplay = ":" + x11_sock[1:]
        print("M53 desktop:", mango_sock, wayland_name, xdisplay)

        def set_rooms(changes):
            call = "gdbus call --system --dest io.github.kcanady21.Gimbal1 --object-path /io/github/kcanady21/Gimbal1 --method io.github.kcanady21.Gimbal1.SetRooms"
            machine.succeed(f"{call} '{json.dumps(changes)}'")

        def desktop(cmd):
            return ada(f"export WAYLAND_DISPLAY={wayland_name} MANGO_INSTANCE_SIGNATURE={mango_sock} DISPLAY={xdisplay}; {cmd}")

        def app_log(app):
            return f"/home/ada/.local/share/gimbal/rooms/{app}/log.jsonl"

        def no_desktop(app):
            log = machine.succeed(f"cat {app_log(app)} 2>/dev/null || true")
            assert '"kind":"desktop"' not in log, log
            state = machine.succeed(f"cat /home/ada/.local/share/gimbal/rooms/{app}/room.json 2>/dev/null || true")
            assert "Desktop:" not in state, state

        def is_png(path):
            if machine.execute(f"test -s {path}")[0] != 0:
                return False
            return "PNG image data" in machine.succeed(f"file {path}")

        def wait_log(app, snippet):
            machine.wait_until_succeeds(
                f"grep -qF {shlex.quote(snippet)} {app_log(app)}",
                timeout=datetime.timedelta(seconds=10),
            )
            return machine.succeed(f"cat {app_log(app)}")

        # 1. A real enabled output: Mango on bochs DRM, Xwayland, grim outside a room.
        monitors = json.loads(desktop("mmsg get all-monitors"))
        active = [m for m in monitors["monitors"] if m["active"] and m["width"] > 0 and m["height"] > 0]
        assert active and not active[0]["name"].startswith("HEAD"), monitors
        machine.succeed("rm -f /tmp/m53-desktop.png")
        desktop("grim /tmp/m53-desktop.png")
        assert is_png("/tmp/m53-desktop.png"), machine.succeed("file /tmp/m53-desktop.png")

        # 2. On blocks all four.
        set_rooms([{"do":"mode","app":"on","mode":"on"}])
        desktop("echo m53-secret | wl-copy >/dev/null 2>&1")
        time.sleep(0.3)
        out = desktop("gimbal-room run on -- sh -c 'timeout 10 ${clients}/bin/m53key 30 >/tmp/m53-on-key.out 2>&1; echo key=$?; timeout 10 ${clients}/bin/m53ptr 640 400 >/tmp/m53-on-ptr.out 2>&1; echo ptr=$?; rm -f /tmp/m53-on.png; timeout 10 grim /tmp/m53-on.png >/tmp/m53-on-grim.out 2>&1; echo grim=$?; timeout 2 wl-paste -n >/tmp/m53-on-paste.out 2>/dev/null; echo paste=$?; m53-uinput-probe >/tmp/m53-on-uinput.out 2>&1; echo uinput=$?; sleep 1'")
        assert "key=1" in out and "ptr=1" in out and "uinput=0" in out, out
        assert "grim=0" not in out, out
        key = machine.succeed("cat /tmp/m53-on-key.out")
        assert "no virtual keyboard" in key, key
        ptr = machine.succeed("cat /tmp/m53-on-ptr.out")
        assert "no virtual pointer" in ptr, ptr
        assert machine.execute("test ! -s /tmp/m53-on.png")[0] == 0, "On mode took a picture"
        assert machine.execute("test ! -s /tmp/m53-on-paste.out")[0] == 0, "On read the clipboard"
        ui = machine.succeed("cat /tmp/m53-on-uinput.out")
        assert "char 0" in ui and "open-ok" in ui and "ENOTTY" in ui, ui
        got = wait_log("on", '"kind":"desktop","what":"clipboard","blocked":true')
        got = wait_log("on", '"kind":"desktop","what":"typing","detail":"uinput","blocked":true')

        # 3. Each Allow word opens its ability.
        set_rooms([
            {"do":"mode","app":"allowtype","mode":"on"},
            {"do":"allow","app":"allowtype","what":"typing"},
        ])
        out = desktop("gimbal-room run allowtype -- sh -c 'timeout 10 ${clients}/bin/m53key 30 >/tmp/m53-at-key.out 2>&1; echo key=$?; timeout 10 ${clients}/bin/m53ptr 640 400 >/tmp/m53-at-ptr.out 2>&1; echo ptr=$?; m53-uinput-probe >/tmp/m53-at-uinput.out 2>&1; echo uinput=$?; sleep 0.5'")
        assert "key=0" in out and "ptr=0" in out and "uinput=0" in out, out
        assert "no virtual" not in machine.succeed("cat /tmp/m53-at-key.out /tmp/m53-at-ptr.out")
        ui = machine.succeed("cat /tmp/m53-at-uinput.out")
        assert "char 1" in ui and "open-ok" in ui, ui
        at_log = machine.succeed(f"cat {app_log('allowtype')} 2>/dev/null || true")
        assert "uinput" not in at_log, at_log

        set_rooms([
            {"do":"mode","app":"allowscreen","mode":"on"},
            {"do":"allow","app":"allowscreen","what":"screen"},
        ])
        machine.succeed("rm -f /tmp/m53-as.png")
        out = desktop("gimbal-room run allowscreen -- sh -c 'timeout 10 grim /tmp/m53-as.png >/tmp/m53-as-grim.out 2>&1; echo grim=$?; sleep 0.5'")
        assert "grim=0" in out, out
        assert is_png("/tmp/m53-as.png"), machine.succeed("file /tmp/m53-as.png")

        set_rooms([
            {"do":"mode","app":"allowclip","mode":"on"},
            {"do":"allow","app":"allowclip","what":"clipboard"},
        ])
        desktop("echo outside-allow | wl-copy >/dev/null 2>&1")
        time.sleep(0.3)
        out = desktop("gimbal-room run allowclip -- sh -c 'timeout 3 wl-paste -n >/tmp/m53-ac-paste.out 2>/dev/null; echo paste=$?; sleep 0.5'")
        assert "paste=0" in out, out
        assert machine.succeed("cat /tmp/m53-ac-paste.out").strip() == "outside-allow"

        # 4. Recording blocks nothing and logs typing, screen and clipboard as allowed.
        set_rooms([{"do":"mode","app":"rec","mode":"recording"}])
        desktop("echo outside-rec | wl-copy >/dev/null 2>&1")
        time.sleep(0.3)
        out = desktop("gimbal-room run rec -- sh -c 'timeout 10 ${clients}/bin/m53key 30 >/tmp/m53-rec-key.out 2>&1; echo key=$?; timeout 10 ${clients}/bin/m53ptr 640 400 >/tmp/m53-rec-ptr.out 2>&1; echo ptr=$?; rm -f /tmp/m53-rec.png; timeout 10 grim /tmp/m53-rec.png >/tmp/m53-rec-grim.out 2>&1; echo grim=$?; timeout 3 wl-paste -n >/tmp/m53-rec-paste.out 2>/dev/null; echo paste=$?; sleep 1'")
        assert "key=0" in out and "ptr=0" in out and "grim=0" in out, out
        assert is_png("/tmp/m53-rec.png"), machine.succeed("file /tmp/m53-rec.png")
        assert machine.succeed("cat /tmp/m53-rec-paste.out").strip() == "outside-rec"
        for word in ["typing", "screen", "clipboard"]:
            wait_log("rec", f'"kind":"desktop","what":"{word}","blocked":false')

        # 5. Drawing over other windows still works in On mode, with nothing allowed.
        set_rooms([{"do":"mode","app":"layer","mode":"on"}])
        out = desktop("gimbal-room run layer -- sh -c 'timeout 10 ${clients}/bin/m53lay >/tmp/m53-layer.out 2>&1; echo layer=$?; sleep 0.5'")
        assert "layer=0" in out, out

        # 6. Copy and paste always work in front in an On room, with no notice
        #    and no desktop log line.
        set_rooms([{"do":"mode","app":"copyout","mode":"on"}])
        out = desktop("""
gimbal-room run copyout -- sh -c 'echo inside-copy | wl-copy -f >/dev/null 2>&1 & c=$!; sleep 3; kill $c 2>/dev/null; wait $c 2>/dev/null || true' >/tmp/m53-copyout.log 2>&1 &
G=$!
got=""
for i in $(seq 1 50); do
  got=$(timeout 1 wl-paste -n 2>/dev/null)
  [ "$got" = "inside-copy" ] && break
  sleep 0.1
done
echo "outside-got=[$got]"
wait $G || true
""")
        assert "outside-got=[inside-copy]" in out, out
        no_desktop("copyout")

        # Wayland window in front.
        set_rooms([{"do":"mode","app":"wayfront","mode":"on"}])
        desktop("echo outside-way | wl-copy >/dev/null 2>&1")
        time.sleep(0.3)
        out = desktop("gimbal-room run wayfront -- sh -c 'timeout 10 ${clients}/bin/m53clip >/tmp/m53-way-clip.out 2>&1; echo rc=$?; sleep 0.5'")
        assert "rc=0" in out, out
        got = machine.succeed("cat /tmp/m53-way-clip.out")
        assert "clip:outside-way" in got, got
        no_desktop("wayfront")

        # X11 window in front, through Xwayland.
        set_rooms([{"do":"mode","app":"x11front","mode":"on"}])
        desktop("echo outside-x11 | wl-copy >/dev/null 2>&1")
        time.sleep(0.3)
        out = desktop("gimbal-room run x11front -- sh -c 'timeout 10 ${clients}/bin/m53x11 >/tmp/m53-x11-clip.out 2>&1; echo rc=$?; sleep 0.5'")
        assert "rc=0" in out, out
        got = machine.succeed("cat /tmp/m53-x11-clip.out")
        assert "got:outside-x11" in got, got
        no_desktop("x11front")

        # Program in a terminal outside the room, with the terminal window in front.
        set_rooms([{"do":"mode","app":"termfront","mode":"on"}])
        desktop("echo outside-term | wl-copy >/dev/null 2>&1")
        machine.succeed("rm -f /tmp/m53-term-go /tmp/m53-term-done /tmp/m53-term-clip.out /tmp/m53-term.log")
        desktop("setsid foot -T M53TERM m53-term >/tmp/m53-term.log 2>&1 < /dev/null &")
        focus = ""
        for _ in range(60):
            focus = desktop("mmsg get focusing-client 2>/dev/null || true")
            if "M53TERM" in focus:
                break
            time.sleep(0.1)
        assert "M53TERM" in focus, focus
        desktop("touch /tmp/m53-term-go")
        machine.wait_until_succeeds("test -e /tmp/m53-term-done", timeout=datetime.timedelta(seconds=20))
        got = machine.succeed("cat /tmp/m53-term-clip.out")
        assert "outside-term" in got and "rc=0" in got, got
        no_desktop("termfront")
        time.sleep(0.5)
  '';
in
pkgs.testers.runNixOSTest {
  name = "rooms";
  nodes.machine = { ... }: {
    imports = [ gimbaldModule ] ++ lib.optional desktop desktopModule;
    services.gimbald.enable = true;
    users.users.ada = { isNormalUser = true; uid = 1000; linger = true; extraGroups = [ "wheel" "render" "video" ]; };
    users.users.bob = { isNormalUser = true; uid = 1001; };
    virtualisation.graphics = false;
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
    ${desktopWait}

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
