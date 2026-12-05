#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# The install-script test set (P6c4), run from the desktop against the build
# VM. Real install scripts run only there, in Gimbal Manager's sandbox.
#
#   tests/install-scripts/run.sh [ID...]      the scripts (all, or these)
#   SKIP_LIBRARIES=1 run.sh ...               without the library check
#
# The VM must be running with the gimbal-nix to test deployed (it reads the
# system's own index and /etc/nixos/lib/deb-depends.nix). Results go to
# results/<date>/ (raw/ and REPORT.md); the exit status is check.py's.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
PROJ=$(cd "$HERE/../.." && pwd)
VM=/mnt/nvme-storage/gimbal-nix/tools/ssh-vm
OUT="$HERE/results/$(date +%F)"
mkdir -p "$OUT/raw"

echo "== copying gimbal-manager to the VM and building gm-sandbox"
tar -C "$PROJ" --exclude=./target --exclude=./.git --exclude=./tests/install-scripts/results -cf - . |
  "$VM" 'rm -rf ~/p6c4-gm && mkdir ~/p6c4-gm && tar -C ~/p6c4-gm -xf -'
GM=$("$VM" 'nix --extra-experimental-features "nix-command flakes" build "path:$HOME/p6c4-gm#gm-sandbox" --no-link --print-out-paths | tail -1')/bin/gm-sandbox
PY=$("$VM" 'nix --extra-experimental-features "nix-command flakes" build nixpkgs#python3 --no-link --print-out-paths | tail -1')/bin/python3
echo "gm-sandbox: $GM"

echo "== the scripts"
"$VM" "rm -rf ~/p6c4-out && $PY -I ~/p6c4-gm/tests/install-scripts/vm-run.py ~/p6c4-gm/tests/install-scripts/scripts.json ~/p6c4-out $GM $*"
if [ -z "${SKIP_LIBRARIES:-}" ]; then
  echo "== the library file names"
  "$VM" "$PY -I ~/p6c4-gm/tests/install-scripts/vm-libraries.py ~/p6c4-gm/tests/install-scripts/libraries.json ~/p6c4-out/libraries.json"
fi
"$VM" 'tar -C ~/p6c4-out -cf - .' | tar -C "$OUT/raw" -xf -
"$VM" 'rm -rf ~/p6c4-out ~/p6c4-gm ~/p6c4-runs'

echo "== the report"
python3 "$HERE/check.py" "$OUT/raw" --report "$OUT/REPORT.md"
