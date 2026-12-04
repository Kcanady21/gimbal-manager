#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# host/run.sh NAME SETTINGS-JSON RUNS : the 22-line test on the desktop, for providers that only run there
# (Claude Code, OpenCode). The desktop has no Nix, so host/shim/nix forwards each nix call to the build VM.
# Needs index.json (copy ~/bench/index.json from the VM) next to cases.json. Output goes to host/out/.
H=$(cd "$(dirname "$0")" && pwd); B=$(dirname "$H"); NAME=$1; SET=$2; RUNS=$3
A="${GM_ASSISTANT:-$B/../../target/release/examples/gm-assistant}"
mkdir -p "$H/out" "$HOME/.cache/gmb"
echo "$SET" > "$H/out/settings-$NAME.json"
for n in $(seq "${FIRST:-1}" "$RUNS"); do
  out="$H/out/$NAME-$n.json"
  ( cd "$H/out" && PATH="$H/shim:$PATH" GM_ASSISTANT_JSON="$out" "$A" ask-full "$H/out/settings-$NAME.json" \
      "$B/index.json" "$B/lines.txt" "$B/script.sh" > "$H/out/$NAME-$n.log" 2>&1 ) \
    || { echo "FAILED $NAME $n: $(tail -1 "$H/out/$NAME-$n.log")"; continue; }
  python3 -I "$B/score.py" "$B/cases.json" "$out"
done
