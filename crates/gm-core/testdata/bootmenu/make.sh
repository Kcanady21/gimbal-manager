#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Runs make.py (see there) in bubblewrap. $1: a nixpkgs source folder.
set -euo pipefail
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
script=$1/nixos/modules/system/boot/loader/limine/limine-install.py
python=$(nix-build --no-out-link -E "(import $1 { }).python3.withPackages (p: [ p.psutil ])")
PATH=$(nix-build --no-out-link -E "(import $1 { }).bubblewrap")/bin:$PATH
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
mkdir -p "$work"/{store,profiles,boot,tools/bin,tools/share/limine,out}
touch "$work/tools/share/limine/BOOTX64.EFI"
# What the script asks of nix-env: a profile's generations, one per line.
cat > "$work/tools/bin/nix-env" <<'STUB'
#!/bin/sh
for l in "$3"-*-link; do n=${l#"$3"-}; echo "${n%-link}"; done | sort -n
STUB
chmod +x "$work/tools/bin/nix-env"
TZ=UTC bwrap --unshare-all --die-with-parent --ro-bind /nix/store /nix/store --ro-bind /bin /bin \
  --ro-bind-try /usr /usr --ro-bind-try /run/current-system/sw /run/current-system/sw \
  --dev /dev --proc /proc --tmpfs /tmp --bind "$work/store" /gimbal-test-store \
  --bind "$work/profiles" /nix/var/nix/profiles --bind "$work/boot" /boot \
  --ro-bind "$work/tools" /tools --bind "$work/out" /out \
  --ro-bind "$here/make.py" /make.py --ro-bind "$script" /limine-install.py \
  --setenv TZ UTC "$python/bin/python3" -B /make.py /limine-install.py /out
cp "$work"/out/*.conf "$here/"
