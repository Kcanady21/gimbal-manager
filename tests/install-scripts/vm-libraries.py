# SPDX-License-Identifier: GPL-3.0-or-later
"""The library file-name check (P6c4, T5), inside the build VM.

python3 -I vm-libraries.py LIBRARIES.JSON OUT/libraries.json

For every entry in gimbal-nix's lib/deb-depends.nix (from the system's own
/etc/nixos and its pinned nixpkgs), the library file the Debian name
promises must be in one of the mapped nixpkgs packages' library output
(`lib.getLib`, what nix-ld and deb-app.nix use). The packages are fetched
from the binary cache, not built.
"""

import json
import os
import re
import subprocess
import sys

EVAL = r"""
let
  f = builtins.getFlake "path:/etc/nixos";
  pkgs = import f.inputs.nixpkgs { system = "x86_64-linux"; config.allowUnfree = true; };
  m = import /etc/nixos/lib/deb-depends.nix pkgs;
in builtins.mapAttrs (n: ps: map (p: (pkgs.lib.getLib p).outPath) ps) m
"""


def candidates(deb, exceptions):
    """The file names a Debian library package promises, by Debian policy:
    libfoo3 -> libfoo.so.3, libfuse3-3 -> libfuse3.so.3, libatk1.0-0 ->
    libatk-1.0.so.0. Ubuntu's t64 rename doesn't change the file."""
    if deb in exceptions:
        return [exceptions[deb]]
    name = re.sub(r"t64$", "", deb)
    m = re.match(r"^(lib.*\d)-(\d[\d.]*)$", name) or re.match(r"^(lib.*?)(\d[\d.]*)$", name)
    if not m:
        return []
    base, ver = m.groups()
    out = [f"{base}.so.{ver}"]
    dashed = re.sub(r"([^\d.-])(\d[\d.]*)$", r"\1-\2", base)
    if dashed != base:
        out.append(f"{dashed}.so.{ver}")
    return out


def files_in(path):
    found = []
    for sub in ("lib", "lib64"):
        top = os.path.join(path, sub)
        for dirpath, dirs, files in os.walk(top):
            found += files
            # lib/ and two levels below (lib/gstreamer-1.0/, lib/x86_64/...).
            if dirpath.count(os.sep) - top.count(os.sep) >= 2:
                dirs[:] = []
    return found


def main():
    exc_path, out_path = sys.argv[1:]
    with open(exc_path) as f:
        exc = json.load(f)
    p = subprocess.run(
        ["nix", "--extra-experimental-features", "nix-command flakes", "eval", "--json",
         "--impure", "--expr", EVAL],
        capture_output=True, text=True, check=True,
    )
    mapping = json.loads(p.stdout)
    paths = sorted({x for ps in mapping.values() for x in ps})
    subprocess.run(["nix-store", "--realise", *paths], capture_output=True, text=True)
    results = []
    for deb, ps in sorted(mapping.items()):
        if deb in exc.get("skip", {}):
            results.append({"deb": deb, "skip": exc["skip"][deb]})
            continue
        if not ps:
            # Mapped to nothing: Gimbal OS itself has it (libc6).
            results.append({"deb": deb, "skip": "mapped to nothing: part of Gimbal OS itself"})
            continue
        want = candidates(deb, exc.get("files", {}))
        found = None
        for path in ps:
            names = files_in(path)
            for w in want:
                hit = [n for n in names if n.lower().startswith(w.lower())]
                if hit:
                    found = f"{os.path.basename(path)}/lib/{sorted(hit)[0]}"
                    break
            if found:
                break
        results.append({"deb": deb, "want": want, "packages": [os.path.basename(x) for x in ps],
                        "found": found})
    with open(out_path, "w") as f:
        json.dump(results, f, indent=1)
    missing = [r["deb"] for r in results if "skip" not in r and not r["found"]]
    print(f"libraries: {len(results)} entries, {len(missing)} without their file")


if __name__ == "__main__":
    main()
