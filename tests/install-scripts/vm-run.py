# SPDX-License-Identifier: GPL-3.0-or-later
"""Runs the install-script test set inside the build VM (P6c4).

python3 -I vm-run.py SCRIPTS.JSON OUT GM-SANDBOX [ID...]

Each script runs in Gimbal Manager's real sandbox through `gm-sandbox
--json`, with a scratch home under ~/p6c4-runs/ that is deleted again.
Scripts marked "install" are then installed into that scratch home and each
new command is run once with --version. gm-sandbox gets the PATH the Store
has (no compiler; M42 A4), and the build tools must come from gimbal-nix's
/etc/gimbal/sandbox-tools. Never run this on Kyle's desktop:
real install scripts run only in the build VM.
"""

import json
import os
import shutil
import subprocess
import sys
import time

INDEX = "/run/current-system/sw/share/gimbal/nixpkgs-apps.json"
# gimbal-nix's build tools for the sandbox (M42 A1).
BUILD_TOOLS = "/etc/gimbal/sandbox-tools/bin"
COMPILERS = ("gcc", "g++", "cc", "c++", "make", "pkg-config")


def store_path():
    """The PATH Gimbal Manager has when the Store runs an installer: the
    system's programs and bubblewrap, and no compiler (M42 A4). Running
    gm-sandbox from a build shell put gcc and make on its PATH and hid that
    the sandbox had none (Hermes's desktop app, Dec 13)."""
    bwrap = shutil.which("bwrap")
    if not bwrap:
        sys.exit("bwrap isn't on PATH")
    path = ":".join(["/run/wrappers/bin", "/run/current-system/sw/bin", os.path.dirname(bwrap)])
    found = [c for c in COMPILERS if shutil.which(c, path=path)]
    if found:
        sys.exit(f"the Store's PATH has {', '.join(found)}: the test would hide a missing build tool")
    return path


def store_env(root):
    keep = ("HOME", "USER", "LOGNAME", "LANG", "SHELL", "NIX_LD", "NIX_LD_LIBRARY_PATH",
            "SSL_CERT_FILE", "NIX_SSL_CERT_FILE", "CURL_CA_BUNDLE")
    env = {k: v for k, v in os.environ.items() if k in keep}
    env.update(PATH=store_path(), GM_SANDBOX_ROOT=root)
    return env


def run_one(script, gm, out):
    root = os.path.expanduser(f"~/p6c4-runs/{script['id']}")
    shutil.rmtree(root, ignore_errors=True)
    os.makedirs(os.path.join(root, "home"))
    cmd = [gm, "--json"]
    if script.get("distro") == "ubuntu":
        cmd += ["--distro", "ubuntu"]
    if script.get("install"):
        cmd += ["--install"]
    # Answers to the installer's questions, in order; any question left
    # gets the default (Enter alone) (P6d A7).
    for a in script.get("answers", []):
        cmd += ["--answer", a]
    # M48 B2: Gimbal OS packages on the run's PATH, as "Try again with …".
    for attr in script.get("with", []):
        cmd += ["--with", attr]
    cmd.append(script["command"])
    env = store_env(root)
    record = {"id": script["id"], "result": None, "error": "", "versions": []}
    started = time.time()
    try:
        p = subprocess.run(cmd, env=env, capture_output=True, text=True, timeout=1200)
        with open(os.path.join(out, f"{script['id']}.log"), "w") as f:
            f.write(p.stderr)
        last = [l for l in p.stdout.splitlines() if l.startswith("{")]
        if last:
            record["result"] = json.loads(last[-1])
        else:
            record["error"] = (p.stderr.strip().splitlines() or ["no output"])[-1]
    except subprocess.TimeoutExpired:
        record["error"] = "gm-sandbox took longer than 20 minutes"
    record["seconds"] = round(time.time() - started, 1)
    res = record["result"] or {}
    installed = res.get("installed") or {}
    if script.get("install") and "id" in installed:
        home = os.path.join(root, "home")
        for c in res.get("commands", []):
            path = os.path.join(home, c["path"])
            venv = dict(
                os.environ,
                HOME=home,
                PATH=f"{home}/.local/bin:{os.path.dirname(path)}:/run/current-system/sw/bin",
            )
            try:
                v = subprocess.run(
                    [path, "--version"], env=venv, capture_output=True, text=True,
                    timeout=30, stdin=subprocess.DEVNULL,
                )
                text = (v.stdout + v.stderr).strip().splitlines()
                record["versions"].append(
                    {"name": c["name"], "exit": v.returncode, "first": text[0][:200] if text else ""}
                )
            except Exception as e:  # noqa: BLE001 - any failure to start counts
                record["versions"].append({"name": c["name"], "exit": -1, "first": str(e)[:200]})
    shutil.rmtree(root, ignore_errors=True)
    with open(os.path.join(out, f"{script['id']}.json"), "w") as f:
        json.dump(record, f, indent=1)
    status = res.get("ending", record["error"] or "?")
    print(f"{script['id']}: {status} in {record['seconds']} s", flush=True)


def main():
    scripts_path, out, gm, *only = sys.argv[1:]
    os.makedirs(out, exist_ok=True)
    # The build tools come from gimbal-nix (A1), not from this PATH.
    tools = os.path.realpath(BUILD_TOOLS) if os.path.isdir(BUILD_TOOLS) else None
    if not tools or not all(os.path.exists(os.path.join(tools, c)) for c in ("gcc", "g++", "make")):
        sys.exit(f"{BUILD_TOOLS} is missing or incomplete: deploy a gimbal-nix with M42 A1")
    with open(os.path.join(out, "environment.json"), "w") as f:
        json.dump({"path": store_path(), "buildTools": tools}, f, indent=1)
    print(f"the Store's PATH: {store_path()}\nbuild tools: {tools}", flush=True)
    with open(scripts_path) as f:
        scripts = json.load(f)["scripts"]
    with open(INDEX) as f:
        index = json.load(f)
    with open(os.path.join(out, "index.json"), "w") as f:
        json.dump(
            {
                "commands": sorted(index.get("commands", {})),
                "recipes": {k: v.get("links", []) for k, v in index.get("recipes", {}).items()},
            },
            f,
            indent=1,
        )
    for s in scripts:
        if only and s["id"] not in only:
            continue
        run_one(s, gm, out)


if __name__ == "__main__":
    main()
