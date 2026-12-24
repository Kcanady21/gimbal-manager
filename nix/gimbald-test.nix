# SPDX-License-Identifier: GPL-3.0-or-later
# A NixOS VM test for gimbald's system side: D-Bus activation and policy,
# polkit, the real nix-store, and the rollback. The machine has no Gimbal
# flake in /etc/nixos, so every rebuild fails; the success path is covered
# by the session-bus tests (crates/gimbald/tests) and gimbal-nix's own VM
# check of an installed system. P1b: gimbald exits when idle, and a switch
# that installs a newer gimbald (the `next` specialisation) hands over to it.
{ pkgs, gimbaldModule, gm-apps }:
pkgs.testers.runNixOSTest {
  name = "gimbald";
  nodes.machine = { config, pkgs, lib, ... }: {
    imports = [ gimbaldModule ];
    services.gimbald.enable = true;
    # P1b: exits after 15 s idle here (600 on installed systems).
    services.gimbald.idleExitSeconds = 15;
    # A newer gimbald, as an update brings: the same package under another
    # store path (same name, so every path keeps its length), so the unit
    # changes. Files that name the package (the compiled wrappers, the D-Bus
    # activation file) are pointed at the copy; the paths have the same
    # length, so binary files stay intact.
    specialisation.next.configuration = {
      services.gimbald.package = lib.mkForce (
        pkgs.runCommand config.services.gimbald.package.name { } ''
          cp -r ${config.services.gimbald.package} $out
          chmod -R u+w $out
          grep -rl ${config.services.gimbald.package} $out \
            | xargs sed -i "s|${config.services.gimbald.package}|$out|g"
        ''
      );
    };
    users.users.ada = {
      isNormalUser = true;
      password = "test";
    };
    # Pinning a Flatpak (M45) runs the system's own `flatpak mask`.
    services.flatpak.enable = true;
    xdg.portal = {
      enable = true;
      extraPortals = [ pkgs.xdg-desktop-portal-gtk ];
      config.common.default = "*";
    };
    environment.systemPackages = [ gm-apps pkgs.dpkg pkgs.squashfsTools pkgs.python3 ];
  };
  testScript = { nodes, ... }: let
    next = nodes.machine.specialisation.next.configuration.services.gimbald.package;
  in ''
    machine.wait_for_unit("multi-user.target")

    # A real .deb.
    machine.succeed(
        "mkdir -p /root/pkg/DEBIAN /root/pkg/usr/bin",
        "printf 'Package: hello-app\\nVersion: 1.0\\nArchitecture: amd64\\nMaintainer: Test <t@example.com>\\nDescription: Hello for tests\\n' > /root/pkg/DEBIAN/control",
        "printf '#!/bin/sh\\necho hi\\n' > /root/pkg/usr/bin/hello-app && chmod +x /root/pkg/usr/bin/hello-app",
        "dpkg-deb --build --root-owner-group /root/pkg /root/hello-app.deb",
        "cp /root/hello-app.deb /home/ada/ && chown ada /home/ada/hello-app.deb",
    )

    # Not running until the first call (D-Bus activation).
    machine.fail("systemctl is-active gimbald")

    # Root may (polkit allows uid 0). The rebuild fails here, so the install
    # is rolled back: no apps.json, no GC root.
    out = machine.fail("gm-apps install /root/hello-app.deb")
    print(out)
    assert "failed: Couldn't install Hello for tests (hello-app)" in out, out
    assert "Nothing was changed" in out, out
    assert "hello-app 1.0 from Test <t@example.com>" in out, out
    assert "Trying again in compatibility mode" in out, out
    machine.succeed("systemctl is-active gimbald")
    machine.fail("test -e /etc/nixos/apps.json")
    machine.fail("test -e /nix/var/nix/gcroots/gimbal/hello-app")
    machine.succeed("test -z \"$(ls -A /var/lib/gimbal/incoming)\"")
    # The .deb itself went into the store (and is garbage now).
    machine.succeed("test -n \"$(find /nix/store -maxdepth 1 -name '*-hello-app_1.0_amd64.deb')\"")
    machine.succeed("grep -q 'Trying again in compatibility mode' /var/lib/gimbal/logs/job-1.log")

    # An ordinary user has no polkit agent here, so polkit says no and
    # nothing runs.
    out = machine.fail("su - ada -c 'gm-apps install /home/ada/hello-app.deb'")
    print(out)
    assert "Not allowed" in out, out
    out = machine.fail("su - ada -c 'gm-apps apply'")
    assert "Not allowed" in out, out
    machine.fail("test -e /var/lib/gimbal/logs/job-2.log")

    # The policy and the actions are installed.
    machine.succeed("pkaction --action-id io.github.kcanady21.gimbal.manage-apps")
    machine.succeed("pkaction --action-id io.github.kcanady21.gimbal.apply")
    machine.succeed("pkaction --action-id io.github.kcanady21.gimbal.go-back")
    machine.succeed("pkaction --action-id io.github.kcanady21.gimbal.history")
    machine.succeed("pkaction --action-id io.github.kcanady21.gimbal.drives")

    # P5a: an AppImage, made of a minimal ELF runtime (64-byte header, one
    # null section header) and a real SquashFS image. gimbald reads it with
    # its own unsquashfs, adds it to the real store, and rolls back when the
    # rebuild fails, as for the .deb.
    machine.succeed(
        "mkdir -p /root/appdir/usr/share/applications",
        "printf '[Desktop Entry]\\nName=Example Tool\\nExec=tool\\n' > /root/appdir/usr/share/applications/org.example.Tool.desktop",
        "ln -s usr/share/applications/org.example.Tool.desktop /root/appdir/org.example.Tool.desktop",
        "mksquashfs /root/appdir /root/image.sqfs -quiet -all-root -noappend",
        "python3 -c 'import struct,sys; h=bytearray(64); h[0:4]=b\"\\x7fELF\"; h[4]=2; h[5]=1; h[6]=1; h[8:11]=b\"AI\\x02\"; h[18:20]=struct.pack(\"<H\",62); h[40:48]=struct.pack(\"<Q\",64); h[58:60]=struct.pack(\"<H\",64); h[60:62]=struct.pack(\"<H\",1); sys.stdout.buffer.write(bytes(h)+bytes(64)+open(\"/root/image.sqfs\",\"rb\").read())' > /root/Tool-1.0-x86_64.AppImage",
    )
    print(machine.succeed("gm-apps inspect-appimage /root/Tool-1.0-x86_64.AppImage"))
    out = machine.fail("gm-apps install-appimage /root/Tool-1.0-x86_64.AppImage https://example.com/Tool.AppImage")
    print(out)
    assert "Example Tool 1.0 (org.example.Tool)" in out, out
    assert "failed: Couldn't install Example Tool. Nothing was changed." in out, out
    machine.fail("test -e /etc/nixos/apps.json")
    machine.fail("test -e /nix/var/nix/gcroots/gimbal/org.example.Tool")
    machine.succeed("test -z \"$(ls -A /var/lib/gimbal/incoming)\"")
    machine.succeed("test -n \"$(find /nix/store -maxdepth 1 -name '*-org.example.Tool-1.0.AppImage')\"")
    out = machine.fail("su - ada -c 'gm-apps install-appimage /root/Tool-1.0-x86_64.AppImage'")
    assert "Not allowed" in out or "Couldn't open" in out, out

    # M45: a Flatpak is pinned and unpinned through the real service, with
    # what its unit has on its PATH.
    def set_pinned(what):
        job = machine.succeed(
            "busctl call io.github.kcanady21.Gimbal1 /io/github/kcanady21/Gimbal1 "
            f"io.github.kcanady21.Gimbal1 SetPinned 'a(ss)' 1 org.example.Player {what}"
        ).split()[1]
        log = f"/var/lib/gimbal/logs/job-{job}.log"
        machine.wait_until_succeeds(
            "busctl get-property io.github.kcanady21.Gimbal1 /io/github/kcanady21/Gimbal1 "
            "io.github.kcanady21.Gimbal1 Busy | grep -q false",
            timeout=30,
        )
        print(machine.succeed(f"cat {log}"))
        return machine.succeed("flatpak mask --system")

    assert "org.example.Player" not in machine.succeed("flatpak mask --system")
    masked = set_pinned("mask-flatpak")
    assert "org.example.Player" in masked, masked
    masked = set_pinned("unmask-flatpak")
    assert "org.example.Player" not in masked, masked

    # P1b: a new gimbald takes over after an update.
    def main_exe():
        pid = machine.succeed("systemctl show -p MainPID --value gimbald").strip()
        return machine.succeed(f"readlink /proc/{pid}/exe").strip()

    # Idle: it exits on its own, and the unit ends clean, not failed.
    machine.wait_until_fails("systemctl is-active gimbald", timeout=60)
    assert machine.succeed("systemctl show -p Result --value gimbald").strip() == "success"
    print(machine.succeed("journalctl -u gimbald --no-pager | tail -8"))

    # A switch made outside gimbald (as `gimbal update` does) while it runs:
    # the switch reloads it (Retire), the switch succeeds, gimbald exits,
    # and the next call runs the new one.
    machine.fail("gm-apps apply")
    machine.succeed("systemctl is-active gimbald")
    old_exe = main_exe()
    assert "${next}" not in old_exe, old_exe
    print(machine.succeed("/run/current-system/specialisation/next/bin/switch-to-configuration test 2>&1"))
    machine.wait_until_fails("systemctl is-active gimbald", timeout=15)
    assert machine.succeed("systemctl show -p Result --value gimbald").strip() == "success"
    machine.fail("gm-apps apply")
    new_exe = main_exe()
    assert new_exe.startswith("${next}/"), new_exe
    # Job numbers continued across the restarts: no log was written twice.
    logs = machine.succeed("ls /var/lib/gimbal/logs").split()
    print(logs)
    assert len(logs) == len(set(logs))

    # A stop (shutdown, reboot) of an idle gimbald: quick and clean.
    machine.succeed("timeout 20 systemctl stop gimbald")
    assert machine.succeed("systemctl show -p Result --value gimbald").strip() == "success"
  '';
}
