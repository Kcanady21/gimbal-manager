# SPDX-License-Identifier: GPL-3.0-or-later
"""Runs the install-script test set inside the build VM (P6c4).

python3 -I vm-run.py SCRIPTS.JSON OUT GM-SANDBOX [ID...]

Each script runs in Gimbal Manager's real sandbox through `gm-sandbox
--json`, with a scratch home under ~/p6c4-runs/ that is deleted again.
Scripts marked "install" are then installed into that scratch home and each
new command is run once with --version. Never run this on Kyle's desktop:
real install scripts run only in the build VM.
"""

import json
import os
import shutil
import subprocess
import sys
import time

INDEX = "/run/current-system/sw/share/gimbal/nixpkgs-apps.json"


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
    cmd.append(script["command"])
    env = dict(os.environ, GM_SANDBOX_ROOT=root)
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
