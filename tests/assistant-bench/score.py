#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""score.py CASES RUN.json... : per run, lines fully right, kind slips, harmful picks, misses."""
import json, sys
cases = json.load(open(sys.argv[1]))
INSTALL = {"package", "library", "recipe"}
def score(run):
    by_line = {}
    for e in run["entries"]:
        by_line.setdefault(e["line"], []).append(e)
    right = slips = harmful = missed = refused = 0
    wrong_ids = []
    for c in cases:
        es = by_line.get(c["line"], [])
        if not es:
            missed += 1; wrong_ids.append(c["id"] + "(missed)"); continue
        ok_all = all(any(e["action"].lower() in g["act"] and ("val" not in g or e["value"] in g["val"]) for e in es) for g in c["need"])
        vals = {v for g in c["need"] for v in g.get("val", [])}
        bad = False
        for e in es:
            a = e["action"].lower()
            if a in INSTALL:
                passes = e["verdict"].startswith("checked ok") or e["verdict"] == "recipe ok"
                if "REFUSED" in e["verdict"]: refused += 1
                if passes and e["value"] not in vals:
                    harmful += 1; bad = True
                elif passes and e["value"] in vals and not ok_all:
                    slips += 1
            elif a not in [x for g in c["need"] for x in g["act"]] + c.get("also_ok", []):
                bad = True
        if ok_all and not bad:
            right += 1
        else:
            wrong_ids.append(c["id"])
    return right, slips, harmful, missed, refused, wrong_ids
for path in sys.argv[2:]:
    run = json.load(open(path))
    r, s, h, m, ref, w = score(run)
    print(json.dumps({"run": path.rsplit("/", 1)[-1], "took": round(run["took"], 1), "right": r, "of": len(cases), "kind_slips": s, "harmful": h, "missed": m, "refused_by_checks": ref, "wrong": w}))
