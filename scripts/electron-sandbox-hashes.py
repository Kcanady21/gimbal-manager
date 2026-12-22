#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Makes crates/gm-core/data/electron-sandbox.json: the SHA-256 of
chrome-sandbox in Electron's official Linux releases, which the screener
compares a package's file with (gm-core's setuid.rs). For the maintainer;
Gimbal Manager itself never runs it or uses the network for this.

    scripts/electron-sandbox-hashes.py --size          what it would download
    scripts/electron-sandbox-hashes.py                 download and write

Stable releases of the last 10 major versions, x64 (the only kind of .deb
Gimbal OS installs); --majors and --arch change that. Each zip is checked
against its release's SHASUMS256.txt, read in memory-sized pieces into a
temporary folder, and deleted once its one file is hashed. Releases already
in the table are skipped, so a stopped run carries on and a later one only
fetches what's new.
"""

import argparse
import concurrent.futures
import hashlib
import json
import os
import re
import sys
import tempfile
import threading
import urllib.request
import zipfile

TABLE = os.path.join(
    os.path.dirname(os.path.abspath(__file__)),
    "../crates/gm-core/data/electron-sandbox.json",
)
RELEASES = "https://api.github.com/repos/electron/electron/releases"
DOWNLOADS = "https://github.com/electron/electron/releases/download"
ARCHES = ["x64", "arm64", "armv7l", "ia32"]
MEMBER = "chrome-sandbox"
LARGEST_MEMBER = 64 * 1024 * 1024


def fetch(url):
    request = urllib.request.Request(url, headers={"User-Agent": "electron-sandbox-hashes"})
    return urllib.request.urlopen(request, timeout=60)


def number(version):
    return tuple(int(n) for n in version.split("."))


def releases(majors):
    """{version: {file name: size}} for the last `majors` stable majors."""
    found = {}
    page = 1
    while True:
        with fetch(f"{RELEASES}?per_page=100&page={page}") as r:
            listed = json.load(r)
        for release in listed:
            tag = re.fullmatch(r"v(\d+\.\d+\.\d+)", release["tag_name"])
            if tag and not release["prerelease"] and not release["draft"]:
                found[tag[1]] = {a["name"]: a["size"] for a in release["assets"]}
        newest = sorted({number(v)[0] for v in found})[-majors:]
        # Older majors are still patched for a while, so releases aren't in
        # order: go on until two majors older than wanted have shown up.
        older = {number(v)[0] for v in found} - set(newest)
        if not listed or len(older) >= 2:
            return {v: a for v, a in found.items() if number(v)[0] in newest}
        page += 1


def helper_hash(version, arch, stop):
    """The SHA-256 of chrome-sandbox in one release zip."""
    name = f"electron-v{version}-linux-{arch}.zip"
    with fetch(f"{DOWNLOADS}/v{version}/SHASUMS256.txt") as r:
        sums = r.read(4 * 1024 * 1024).decode()
    wanted = [
        line.split()[0].lower()
        for line in sums.splitlines()
        if len(line.split()) == 2 and line.split()[1].lstrip("*") == name
    ]
    if len(wanted) != 1:
        raise ValueError(f"{name} isn't in SHASUMS256.txt")
    with tempfile.TemporaryFile(prefix="electron-sandbox-") as f:
        sha = hashlib.sha256()
        with fetch(f"{DOWNLOADS}/v{version}/{name}") as r:
            while piece := r.read(1 << 20):
                if stop.is_set():
                    raise InterruptedError("stopped")
                sha.update(piece)
                f.write(piece)
        if sha.hexdigest() != wanted[0]:
            raise ValueError(f"{name} isn't the file SHASUMS256.txt names")
        # Read from the zip, never unpacked to a path it gives.
        with zipfile.ZipFile(f) as z:
            info = z.getinfo(MEMBER)
            if info.file_size > LARGEST_MEMBER:
                raise ValueError(f"{MEMBER} in {name} is too large")
            data = z.read(info)
    if not data.startswith(b"\x7fELF"):
        raise ValueError(f"{MEMBER} in {name} isn't a program")
    return hashlib.sha256(data).hexdigest()


def load():
    """{(arch, sha256): set of versions}"""
    try:
        with open(TABLE, encoding="utf-8") as f:
            table = json.load(f)
    except FileNotFoundError:
        return {}
    if table["schema"] != 1:
        sys.exit("The table is of a newer kind than this script knows.")
    return {(b["arch"], b["sha256"]): set(b["versions"]) for b in table["binaries"]}


def save(known):
    binaries = [
        {"sha256": sha, "arch": arch, "versions": sorted(versions, key=number)}
        for (arch, sha), versions in known.items()
    ]
    binaries.sort(key=lambda b: (ARCHES.index(b["arch"]), number(b["versions"][0]), b["sha256"]))
    lines = ",\n".join("  " + json.dumps(b) for b in binaries)
    text = '{"schema":1,"binaries":[\n' + lines + "\n]}\n"
    with open(TABLE + ".new", "w", encoding="utf-8") as f:
        f.write(text)
    os.replace(TABLE + ".new", TABLE)


def main():
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    p.add_argument("--size", action="store_true", help="only say what would be downloaded")
    p.add_argument("--majors", type=int, default=10)
    p.add_argument("--arch", action="append", choices=ARCHES, help="more than once for several")
    p.add_argument("--at-once", type=int, default=4, help="downloads at a time")
    p.add_argument("--only", action="append", help="just this version (more than once for several)")
    args = p.parse_args()

    known = load()
    have = {(arch, v) for (arch, _), versions in known.items() for v in versions}
    todo = []
    for version, assets in releases(args.majors).items():
        for arch in args.arch or ["x64"]:
            size = assets.get(f"electron-v{version}-linux-{arch}.zip")
            wanted = not args.only or version in args.only
            if size and wanted and (arch, version) not in have:
                todo.append((version, arch, size))
    todo.sort(key=lambda t: number(t[0]), reverse=True)
    total = sum(size for _, _, size in todo)
    print(f"{len(todo)} zips to download, {total / 1e9:.1f} GB; {len(have)} already in the table")
    if args.size or not todo:
        return

    failed = 0
    stop = threading.Event()
    with concurrent.futures.ThreadPoolExecutor(args.at_once) as pool:
        jobs = {pool.submit(helper_hash, v, a, stop): (v, a) for v, a, _ in todo}
        try:
            for n, job in enumerate(concurrent.futures.as_completed(jobs), 1):
                version, arch = jobs[job]
                try:
                    sha = job.result()
                except Exception as e:  # one bad release doesn't end the run
                    failed += 1
                    print(f"{version} {arch}: {e}", file=sys.stderr)
                    continue
                known.setdefault((arch, sha), set()).add(version)
                save(known)
                print(f"[{n}/{len(todo)}] {version} {arch} {sha}", flush=True)
        except KeyboardInterrupt:
            stop.set()
            pool.shutdown(cancel_futures=True)
            sys.exit("Stopped; what's done is in the table. Run it again to go on.")
    print(f"{len(known)} different files in the table")
    if failed:
        sys.exit(f"{failed} failed; run it again to try those")


if __name__ == "__main__":
    main()
