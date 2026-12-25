#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Makes this folder's *.conf: what nixpkgs' limine-install.py writes for a
few made-up systems, some marked as known good (M55). The tests in
src/bootmenu.rs read them. After a change in nixpkgs' script:

    make.sh PATH-OF-NIXPKGS

It runs the script itself, in bubblewrap, with scratch folders for the boot
partition and /nix/var/nix/profiles; nothing outside them can change.
"""
import json
import os
import subprocess
import sys
import time

STORE = "/gimbal-test-store"  # written as /nix/store in the files
script, out = sys.argv[1], sys.argv[2]
PROFILES = "/nix/var/nix/profiles"

# number: (store name, Linux, seconds after Dec 1, 2026 12:00 UTC)
SYSTEMS = {n: (f"{'abcdefghjk'[n % 10]}{n}", "7.3.6" if n < 90 else "7.4.0", (n - 70) * 86_400)
           for n in (71, 88, 89, 90, 91, 92)}


def system(n, specialisation=None):
    name, linux, _ = SYSTEMS[n]
    top = f"{STORE}/{name}-nixos-system-gimbal-26.11.20261223.a70507a"
    if os.path.isdir(top):
        return top
    for part, file in (("linux", "bzImage"), ("initrd-linux", "initrd")):
        folder = f"{STORE}/k{linux.replace('.', '')}-{part}-{linux}"
        os.makedirs(folder, exist_ok=True)
        with open(f"{folder}/{file}", "w") as f:
            f.write(f"{part} {linux}\n")
    os.makedirs(top)

    def spec(where, more):
        return {
            "org.nixos.bootspec.v1": {
                "system": "x86_64-linux",
                "init": f"{where}/init",
                "kernel": f"{STORE}/k{linux.replace('.', '')}-linux-{linux}/bzImage",
                "kernelParams": ["quiet", "splash", "root=fstab"],
                "label": f"Gimbal OS Zokor 26.11.20261223.a70507a (Linux {linux})",
                "toplevel": where,
                "initrd": f"{STORE}/k{linux.replace('.', '')}-initrd-linux-{linux}/initrd",
            },
            "org.nixos.specialisation.v1": more,
        }

    more = {}
    if specialisation:
        more[specialisation] = spec(f"{STORE}/s{n}-nixos-system-gimbal-{specialisation}", {})
    with open(f"{top}/boot.json", "w") as f:
        json.dump(spec(top, more), f)
    return top


def link(profile, number, n, folder):
    path = f"{folder}/{profile}-{number}-link"
    os.symlink(system(n), path)
    when = time.mktime((2026, 12, 1, 12, 0, 0, 0, 0, 0)) + SYSTEMS[n][2]
    os.utime(path, (when, when), follow_symlinks=False)
    main = f"{folder}/{profile}"
    if os.path.lexists(main):
        os.unlink(main)
    os.symlink(f"{profile}-{number}-link", main)


def make(name, marks, others=(), in_use=92, specialisation=None):
    subprocess.run(f"rm -rf {STORE}/* {PROFILES}/* /boot/*", shell=True, check=True)
    if specialisation:
        system(*specialisation)
    for n in (88, 89, 90, 91, 92):
        link("system", n, n, PROFILES)
    folder = f"{PROFILES}/system-profiles"
    os.makedirs(folder)
    for n in marks:
        link(f"known-good-{n}", 1, n, folder)
    for other, n in others:
        link(other, 1, n, folder)
    config = {
        "nixPath": "/tools", "maxGenerations": 4, "fileSystems": {},
        "efiSupport": True, "efiMountPoint": "/boot", "efiRemovable": True,
        "canTouchEfiVariables": False, "biosSupport": False, "luksDevices": [],
        "timeout": 5, "enableEditor": False, "panicOnChecksumMismatch": False,
        "validateChecksums": True, "resolution": None, "enrollConfig": False,
        "extraConfig": "", "extraEntries": "", "additionalFiles": {},
        "distroName": "Gimbal OS", "liminePath": "/tools",
        "hostArchitecture": {"family": "x86", "bits": 64},
        "secureBoot": {"enable": False},
        "style": {
            "wallpapers": [], "wallpaperStyle": "stretched", "backdrop": None,
            "graphicalTerminal": {"enable": False},
            "interface": {"resolution": None, "branding": "Gimbal OS", "brandingColor": None,
                          "helpColor": None, "helpColorBright": None, "helpHidden": None},
        },
    }
    with open("/tmp/config.json", "w") as f:
        json.dump(config, f)
    text = open(script).read().replace("@configPath@", "/tmp/config.json")
    with open("/tmp/limine-install.py", "w") as f:
        f.write(text)
    subprocess.run([sys.executable, "-B", "/tmp/limine-install.py", system(in_use)], check=True,
                   stdout=subprocess.DEVNULL)
    menu = open("/boot/limine/limine.conf").read().replace(STORE, "/nix/store")
    with open(f"{out}/{name}.conf", "w") as f:
        f.write(menu)


make("one", [71])
make("two", [90, 71])
make("three-in-use", [71, 92, 90])
make("other-profile", [71], others=[("test", 89)], specialisation=(71, "old-gpu"))
