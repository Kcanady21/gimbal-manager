# SPDX-License-Identifier: GPL-3.0-or-later
# A NixOS VM test for gimbald's system side: D-Bus activation and policy,
# polkit, the real nix-store, and the rollback. The machine has no Gimbal
# flake in /etc/nixos, so every rebuild fails; the success path is covered
# by the session-bus tests (crates/gimbald/tests) and gimbal-nix's own VM
# check of an installed system.
{ pkgs, gimbaldModule, gm-apps }:
pkgs.testers.runNixOSTest {
  name = "gimbald";
  nodes.machine = { pkgs, ... }: {
    imports = [ gimbaldModule ];
    services.gimbald.enable = true;
    users.users.ada = {
      isNormalUser = true;
      password = "test";
    };
    environment.systemPackages = [ gm-apps pkgs.dpkg ];
  };
  testScript = ''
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
  '';
}
