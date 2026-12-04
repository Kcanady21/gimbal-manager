#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# run.sh ENDPOINT THINKINGS MODEL... : the scored assistant test from the build VM.
EP=$1; TH=$2; shift 2
mkdir -p ~/bench/out
[ -f ~/bench/index.json ] || echo "{\"version\":1,\"recipes\":$(nix --extra-experimental-features 'nix-command flakes' eval --json -f ~/chk/recipes/index.nix)}" > ~/bench/index.json
cd ~/gm-nix && git add -A >/dev/null 2>&1
A=$(nix --extra-experimental-features 'nix-command flakes' build --no-link --print-out-paths .#gm-assistant 2>&1 | tail -1)/bin/gm-assistant
for m in "$@"; do n=0; for t in $TH; do n=$((n+1))
  echo "{\"enabled\":true,\"provider\":\"compatible\",\"model\":\"$m\",\"endpoint\":\"$EP\",\"thinking\":\"$t\"}" > ~/bench/settings.json
  out=~/bench/out/$m-$t-$n.json
  GM_ASSISTANT_JSON=$out $A ask-full ~/bench/settings.json ~/bench/index.json ~/bench/lines.txt ~/bench/script.sh > ~/bench/out/$m-$t-$n.log 2>&1 || { echo "FAILED $m $t $n: $(tail -1 ~/bench/out/$m-$t-$n.log)"; continue; }
  python3 ~/bench/score.py ~/bench/cases.json $out
done; done
