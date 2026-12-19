# SPDX-License-Identifier: GPL-3.0-or-later
"""Compares an install-script test run with what's expected (P6c4, T4).

python3 check.py RAW-DIR [--report REPORT.md] [--propose]

Each script gets one result:
- pass: as expected;
- changed: different, but nothing Gimbal promises broke (a new not-needed
  line, a new command, a line gone);
- fail: a recipe's script records a line the recipe doesn't cover, a line
  Gimbal translated isn't translated any more, the script ends differently
  (or its download fails), an expected command is gone or no longer starts,
  the command no longer matches its Gimbal entry or recipe, or a link in
  Gimbal's index has no script in the set.
The library file-name check (T5) fails on any entry without its file.
Exit status 1 when anything fails.

--propose prints an `expect` block from the run for every script that has
none yet, to be checked by hand against the script before it's copied in.
"""

import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
TRANSLATED = ("recipe", "packages", "saved")


def load(path, default=None):
    try:
        with open(path) as f:
            return json.load(f)
    except FileNotFoundError:
        return default


def proposal(record):
    """An `expect` block from one run."""
    r = record.get("result") or {}
    passing = [v["name"] for v in record.get("versions", []) if v["exit"] == 0]
    return {
        "ending": r.get("ending", "error"),
        "knownAs": r.get("knownAs"),
        "recipeFor": r.get("recipeFor"),
        "commands": sorted({c["name"] for c in r.get("commands", [])}),
        "installs": "id" in (r.get("installed") or {}) and r.get("ending") == "finished",
        "versions": sorted(set(passing)),
        "lines": [
            {k: v for k, v in dict(
                key=l["key"],
                kind=l["verdict"]["kind"],
                recipes=l["verdict"].get("recipes"),
                debs=l["verdict"].get("debs"),
            ).items() if v or k == "key"}
            for l in r.get("lines", [])
        ],
    }


def compare(script, record):
    """(result, [messages]) for one script."""
    exp = script.get("expect")
    if exp is None:
        return "new", ["No expected list yet: run with --propose and check it by hand."]
    r = record.get("result") if record else None
    if not r:
        why = (record or {}).get("error") or "no run"
        return "fail", [f"The run gave no result: {why}"]
    fails, changes = [], []
    if r.get("ending") != exp.get("ending"):
        fails.append(f"It ended {r.get('ending')} (code {r.get('code')}), expected {exp.get('ending')}.")
    for field, what in (("knownAs", "Gimbal's entry"), ("recipeFor", "Gimbal's recipe")):
        if r.get(field) != exp.get(field):
            fails.append(f"The command matches {what} {r.get(field)!r}, expected {exp.get(field)!r}.")
    # M48: what it looked for and didn't have, and the lines it printed.
    for field, what in (("notFound", "tools it looked for and didn't have"),
                        ("askedLines", "install lines it printed")):
        if field in exp and r.get(field, []) != exp[field]:
            fails.append(f"The {what} are {r.get(field, [])}, expected {exp[field]}.")
    now_cmds = {c["name"] for c in r.get("commands", [])}
    for c in exp.get("commands", []):
        if c not in now_cmds:
            fails.append(f"It no longer installs the command {c}.")
    # mainCommandsOnly: a script that installs a whole toolchain (aider's
    # Python, poetry's) is checked by its main commands only.
    main_only = script.get("mainCommandsOnly", False)
    for c in sorted(now_cmds - set(exp.get("commands", []))):
        if not main_only:
            changes.append(f"New command: {c}.")
    installed = r.get("installed") or {}
    if exp.get("installs") and "id" not in installed:
        fails.append(f"Install into the scratch home failed: {installed.get('error', 'not tried')}.")
    versions = {v["name"]: v for v in record.get("versions", [])}
    for c in exp.get("versions", []):
        v = versions.get(c)
        if not v or v["exit"] != 0:
            fails.append(f"{c} --version no longer works: {v['first'] if v else 'not run'}.")
    for name, v in versions.items():
        if v["exit"] == 0 and name not in exp.get("versions", []) and not main_only:
            changes.append(f"{name} --version works now ({v['first']}).")

    recipe_script = bool(exp.get("recipeFor") or script.get("recipe"))
    want = {l["key"]: l for l in exp.get("lines", [])}
    seen = set()
    for l in r.get("lines", []):
        key, kind = l["key"], l["verdict"]["kind"]
        seen.add(key)
        old = want.get(key)
        if old is None:
            if kind == "unknown" and recipe_script:
                fails.append(f"New line the recipe doesn't cover: {l['line']}")
            elif kind == "unknown":
                changes.append(f"New line Gimbal can't do: {l['line']}")
            else:
                changes.append(f"New line ({kind}): {l['line']}")
            continue
        if kind == old["kind"]:
            same = (l["verdict"].get("recipes") or None) == (old.get("recipes") or None) and (
                l["verdict"].get("debs") or None) == (old.get("debs") or None)
            if not same:
                changes.append(f"Translated differently now: {l['line']}")
            continue
        if old["kind"] in TRANSLATED and kind == "unknown":
            fails.append(f"Was {old['kind']}, now Gimbal can't do it: {l['line']}")
        elif recipe_script and kind == "unknown":
            fails.append(f"Was {old['kind']}, now not covered: {l['line']}")
        else:
            changes.append(f"Was {old['kind']}, now {kind}: {l['line']}")
    for key in want:
        if key not in seen:
            changes.append(f"Line gone: {key}")
    if fails:
        return "fail", fails + changes
    if changes:
        return "changed", changes
    return "pass", []


def coverage(index, records):
    """Links in Gimbal's index with no script in the set."""
    known = {(rec.get("result") or {}).get("knownAs") for rec in records.values()}
    recipes = {(rec.get("result") or {}).get("recipeFor") for rec in records.values()}
    out = [f"Gimbal knows {k}, but no script in the set is that link." for k in index.get(
        "commands", []) if k not in known]
    out += [f"The {k} recipe has links, but no script in the set is one of them." for k, links in
            index.get("recipes", {}).items() if links and k not in recipes]
    return out


def libraries(results):
    fails, skipped = [], []
    for r in results or []:
        if "skip" in r:
            skipped.append(f"{r['deb']}: {r['skip']}")
        elif not r.get("found"):
            fails.append(
                f"{r['deb']}: none of {', '.join(r['packages'])} has {' or '.join(r['want']) or 'a file the name promises'}"
            )
    return fails, skipped


def main(argv):
    raw = argv[1]
    report_path = None
    if "--report" in argv:
        report_path = argv[argv.index("--report") + 1]
    scripts = load(os.path.join(HERE, "scripts.json"))["scripts"]
    records = {s["id"]: load(os.path.join(raw, f"{s['id']}.json"), {}) for s in scripts}
    if "--propose" in argv:
        for s in scripts:
            if s.get("expect") is None and records.get(s["id"]):
                print(json.dumps({"id": s["id"], "expect": proposal(records[s["id"]])}, indent=1))
        return 0
    results = {s["id"]: compare(s, records.get(s["id"])) for s in scripts if s["id"] in records
               and records[s["id"]]}
    cov = coverage(load(os.path.join(raw, "index.json"), {}), records)
    lib_fails, lib_skipped = libraries(load(os.path.join(raw, "libraries.json")))
    order = {"fail": 0, "new": 1, "changed": 2, "pass": 3}
    lines = ["# Install-script test set: report", ""]
    counts = {k: sum(1 for r, _ in results.values() if r == k) for k in order}
    lines.append(
        f"{len(results)} scripts: {counts['fail']} fail, {counts['changed']} changed, "
        f"{counts['pass']} pass, {counts['new']} without an expected list. "
        f"Coverage: {len(cov)} missing. Libraries: {len(lib_fails)} without their file."
    )
    lines.append("")
    for sid, (res, msgs) in sorted(results.items(), key=lambda x: (order[x[1][0]], x[0])):
        rec = records[sid]
        secs = rec.get("seconds", "?")
        lines.append(f"## {sid}: {res} ({secs} s)")
        lines += [f"- {m}" for m in msgs]
        lines.append("")
    if cov:
        lines += ["## Coverage: fail", ""] + [f"- {m}" for m in cov] + [""]
    if lib_fails or lib_skipped:
        lines += [f"## Libraries: {'fail' if lib_fails else 'pass'}", ""]
        lines += [f"- {m}" for m in lib_fails]
        if lib_skipped:
            lines += ["", "Skipped on purpose:"] + [f"- {m}" for m in lib_skipped]
        lines.append("")
    text = "\n".join(lines)
    if report_path:
        with open(report_path, "w") as f:
            f.write(text)
    print(text)
    failed = counts["fail"] or cov or lib_fails
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
