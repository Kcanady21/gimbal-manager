# SPDX-License-Identifier: GPL-3.0-or-later
# Systems marked as known good (M55), on a machine with the real nix-env,
# store, polkit and Limine boot loader, with gimbal-nix's hook that names the
# boot menu. Run with
#   nix build .#checks.x86_64-linux.known-good
#
# System 1 is marked after an update brought another Linux and before the
# restart. The weekly cleanup then takes its link; the mark alone keeps it,
# with its settings files and its imported app's file. It's started from the
# menu's "Known good systems", gone back to, and a mark that is removed lets
# its system go. The pictures of the menu are in the result.
#
# More systems are made in the machine: copies of its own under other store
# paths, each with a kernel file of its own, that nothing else refers to (a
# specialisation would be kept by its parent).
{ pkgs, gimbaldModule }:
let
  makeSystem = pkgs.writeText "make-system.nix" ''
    { base, sw, name }:
    let
      b = builtins.storePath base;
      tools = builtins.storePath sw;
      run = name: script: derivation {
        inherit name;
        system = "x86_64-linux";
        builder = "''${tools}/bin/bash";
        args = [ "-euc" ("export PATH=''${tools}/bin; mkdir $out; " + script) ];
      };
      # Ends in the shell: `cp` closes its output before it exits, and Nix
      # kills what still runs once a build's output is closed.
      linux = run "linux-''${name}" "cp -L ''${b}/kernel $out/bzImage; cp -L ''${b}/initrd $out/initrd; :";
    in
    run "nixos-system-''${name}" '''
      cp -a ''${b}/. $out/
      chmod -R u+w $out
      kernel=$(readlink -f ''${b}/kernel) initrd=$(readlink -f ''${b}/initrd)
      ln -sfn ''${linux}/bzImage $out/kernel
      ln -sfn ''${linux}/initrd $out/initrd
      find $out -type f | while read -r f; do
        sed -i "s|''${b}|$out|g; s|$kernel|''${linux}/bzImage|g; s|$initrd|''${linux}/initrd|g" "$f"
      done
    '''
  '';
in
pkgs.testers.runNixOSTest {
  name = "known-good";
  nodes.machine = { config, pkgs, ... }: {
    imports = [ gimbaldModule ];
    services.gimbald.enable = true;
    virtualisation = {
      useBootLoader = true;
      useEFIBoot = true;
      efi.keepVariables = true;
      diskSize = 4096;
    };
    boot.loader = {
      timeout = 5;
      efi.canTouchEfiVariables = true;
      limine = {
        enable = true;
        efiSupport = true;
        maxGenerations = 12;
        # As gimbal-nix's base.nix.
        extraInstallCommands = "${config.services.gimbald.package}/bin/gimbal-client boot-names || true";
      };
    };
    system.nixos.distroName = "Gimbal OS";
    nix.settings.substituters = pkgs.lib.mkForce [ ];
    users.users = {
      # An administrator, and someone who isn't.
      ada = { isNormalUser = true; extraGroups = [ "wheel" ]; };
      bob.isNormalUser = true;
    };
    environment.etc."make-system.nix".source = makeSystem;
  };
  testScript = ''
    import json
    import time

    P = "/nix/var/nix/profiles"
    CONF = "/boot/limine/limine.conf"


    def profile_links():
        return set(machine.succeed(f"ls {P} | grep '^system-[0-9]'").split())


    def menu():
        """The boot menu: [(heading or entry, comment, the system it starts)]."""
        out = []
        for line in machine.succeed(f"cat {CONF}").split("\n"):
            if line.startswith("/"):
                out.append([line, "", ""])
            elif out and line.startswith("comment: "):
                out[-1][1] = line.removeprefix("comment: ")
            elif out and line.startswith("cmdline: "):
                out[-1][2] = line.split("init=")[1].split("/init")[0]
        for entry in out:
            print(entry)
        return out


    def make(name):
        return machine.succeed(
            f"nix-build --no-out-link /etc/make-system.nix --argstr base {one} --argstr sw {sw} --argstr name {name}"
        ).strip().split("\n")[-1]


    def use(system):
        """As an update: the next system, switched to."""
        machine.succeed(f"nix-env -p {P}/system --set {system}")
        print(machine.succeed(f"{system}/bin/switch-to-configuration switch 2>&1"))


    def cleanup():
        """The weekly cleanup, three weeks later."""
        for link in profile_links():
            if link != machine.succeed(f"readlink {P}/system").strip():
                machine.succeed(f"touch -h -d '21 days ago' {P}/{link}")
        print(machine.succeed("nix-collect-garbage --delete-older-than 14d 2>&1 | tail -3"))


    machine.start(allow_reboot=True)
    machine.wait_for_unit("multi-user.target")
    one = machine.succeed("readlink -f /run/current-system").strip()
    sw = machine.succeed(f"readlink -f {one}/sw").strip()
    machine.succeed(f"mkdir -p /etc/nixos; readlink {P}/system | grep -x system-1-link")

    with subtest("System 1 as gimbald recorded it: its settings and an imported app"):
        machine.succeed("echo 'a .deb' > /root/hello.deb")
        deb = machine.succeed("nix-store --add /root/hello.deb").strip()
        name = deb.split("-", 1)[1]
        apps = json.dumps({"version": 1, "debs": [{"id": "hello", "file": name}]})
        record = json.dumps({
            "version": 1, "generation": 1, "time": 1796000000, "system": one,
            "what": ["Installed Hello, version 1.0."], "files": ["apps.json"],
            "filesKnown": True, "user": "ada",
        })
        machine.succeed(
            "mkdir -p /var/lib/gimbal/generations/1 /nix/var/nix/gcroots/gimbal/generations/1",
            f"echo '{record}' > /var/lib/gimbal/generations/1/record.json",
            f"echo '{apps}' > /var/lib/gimbal/generations/1/apps.json",
            f"ln -s {deb} /nix/var/nix/gcroots/gimbal/generations/1/hello",
            "echo '{\"version\": 1}' > /etc/nixos/apps.json",
        )

    with subtest("An update brings another Linux; the mark is for the system that was started"):
        two = make("two")
        use(two)
        assert machine.succeed("readlink -f /run/current-system").strip() == two
        out = machine.fail("su - bob -c 'gimbal-client good' 2>&1")
        assert "Not allowed" in out, out
        # An administrator needs no password.
        out = machine.succeed("su - ada -c 'gimbal-client good'")
        print(out)
        assert "You haven't restarted since the last update" in out, out
        assert "Marked the system from " in out, out
        assert machine.succeed(f"readlink -f {P}/system-profiles/known-good-1").strip() == one
        shown = menu()
        assert shown[0][0] == "/Gimbal OS" and shown[0][2] == two, shown[0]
        assert shown[0][1].startswith("System 2 in use"), shown[0]
        assert shown[1][0] == "/+Known good systems", shown[1]
        assert "Installed Hello, version 1.0" in shown[2][0] and shown[2][2] == one, shown[2]
        assert shown[2][1].startswith("System 1 · Linux "), shown[2]
        assert shown[3][0] == "/+Earlier systems", shown[3]

    with subtest("The cleanup takes its link, and only the mark keeps it"):
        three = make("three")
        use(three)
        machine.reboot()
        machine.wait_for_unit("multi-user.target")
        assert machine.succeed("readlink -f /run/booted-system").strip() == three
        cleanup()
        # Nix keeps the newest one from before the 14 days: 2.
        assert profile_links() == {"system-2-link", "system-3-link"}, profile_links()
        machine.succeed(f"test -e {one}/init", f"test -e {deb}")
        # What a gimbald from before marks does to a system with no link.
        machine.succeed(
            "rm -r /var/lib/gimbal/generations/1 /nix/var/nix/gcroots/gimbal/generations/1",
            "nix-collect-garbage 2>&1 | tail -1",
            f"test -e {one}/init", f"test -e {deb}",
        )
        out = machine.succeed("su - ada -c 'gimbal-client back --list'")
        print(out)
        assert "Installed Hello" in out and "(known good)" in out, out

    with subtest("The next change writes the menu, with the mark still in it"):
        machine.succeed(f"{three}/bin/switch-to-configuration boot")
        shown = menu()
        assert shown[2][2] == one and shown[1][0] == "/+Known good systems", shown

    with subtest("It starts from the menu's own entry"):
        # The first entry under the group: the third line of the menu.
        machine.succeed(f"sed -i 's/^default_entry: 1$/default_entry: 3/' {CONF}", "sync")
        machine.shutdown()
        machine.start(allow_reboot=True)
        # Not machine.sleep: that one waits until it has started.
        for i in range(8):
            time.sleep(1)
            machine.screenshot(f"menu-{i}")
        machine.wait_for_unit("multi-user.target")
        assert machine.succeed("readlink -f /run/booted-system").strip() == one

    with subtest("Going back to it for good, with its settings and its app's file"):
        out = machine.succeed("gimbal-client back --good")
        print(out)
        assert "Went back to the system from " in out, out
        assert "Installed Hello, version 1.0" in out, out
        assert "left as they were" not in out, out
        assert machine.succeed(f"readlink -f {P}/system").strip() == one
        assert '"hello"' in machine.succeed("cat /etc/nixos/apps.json")
        assert machine.succeed("readlink /nix/var/nix/gcroots/gimbal/hello").strip() == deb
        shown = menu()
        assert shown[0][1].startswith("System 4 in use"), shown[0]
        assert shown[0][2] == one, shown[0]
        machine.succeed(f"grep -x 'default_entry: 1' {CONF}")

    with subtest("A mark that's removed lets its system go"):
        machine.succeed("su - ada -c 'gimbal-client good 3'")
        out = machine.succeed("su - ada -c 'gimbal-client good --remove 1'")
        assert "is cleaned up like any other now" in out, out
        # The computer runs system 1 now; 3 is only an old one. The harshest
        # cleanup there is: every system but the one in use.
        print(machine.succeed("nix-collect-garbage -d 2>&1 | tail -3"))
        assert profile_links() == {"system-4-link"}, profile_links()
        machine.fail(f"test -e {two}")
        machine.succeed(f"test -e {three}/init")
        assert [e[2] for e in menu()][2] == three
        out = machine.succeed("su - ada -c 'gimbal-client good --remove 3'")
        print(out)
        assert "gone from History and the boot menu" in out, out
        shown = menu()
        assert not any(e[2] == three for e in shown), shown
        assert not any("Known good" in e[0] for e in shown), shown
        machine.succeed("nix-collect-garbage")
        machine.fail(f"test -e {three}")
        machine.fail(f"ls -d {P}/system-profiles/known-good-*")
        machine.succeed("test -z \"$(ls -A /var/lib/gimbal/known-good)\"")

    with subtest("And the computer still starts"):
        machine.reboot()
        machine.wait_for_unit("multi-user.target")
        assert machine.succeed("readlink -f /run/booted-system").strip() == one
  '';
}
