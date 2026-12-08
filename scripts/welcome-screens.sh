#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Retakes the welcome tour's screenshots (gimbal-manager-prompts/
# M29-welcome.md, WL6) in the build VM, at Gimbal's default look, and saves
# them as crates/gm-ui/data/welcome/*.jpg (960x540, JPEG 82). Then give each
# card in crates/gm-ui/src/welcome.rs (`cards`) its picture:
#   picture: Some(include_bytes!("../data/welcome/bar.jpg")),
#
# Not run yet: Kyle wants Gimbal OS's proper background first (Dec 8).
#
# Retake them when the bar, the launcher, the layouts tile, Gimbal Manager's
# Library, Gimbal Files or Settings → History look different.
#
# Needs: the build VM running Gimbal OS with its autologin session up
# (gimbal-nix tools/run-vm.sh), and python3 with Pillow here. It opens and
# closes windows in the VM's session only.
set -euo pipefail
here=$(cd -- "$(dirname -- "$0")/.." && pwd)
out=$here/crates/gm-ui/data/welcome
vm=${GIMBAL_VM_SSH:-/mnt/nvme-storage/gimbal-nix/tools/ssh-vm}
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

# Runs a command in the VM's desktop session as kyle.
in_session() {
  "$vm" kyle@ "export XDG_RUNTIME_DIR=/run/user/1000 WAYLAND_DISPLAY=wayland-0
    for s in \$XDG_RUNTIME_DIR/mango-*.sock; do export MANGO_INSTANCE_SIGNATURE=\$s; done
    $1"
}

shot() {
  # The VM logs in automatically, so its login keyring stays locked and
  # apps that read it bring up an unlock prompt. Close it first: it isn't
  # part of what the card shows.
  in_session "pkill -x .gcr-prompter-w >/dev/null 2>&1 || true"
  sleep 0.5
  # grim isn't on Gimbal OS's PATH; the VM has it in the store.
  in_session "g=\$(command -v grim || ls -d /nix/store/*-grim-*/bin/grim | head -1)
    \$g -o Virtual-1 /tmp/welcome-shot.png && cat /tmp/welcome-shot.png" > "$tmp/$1.png"
  python3 - "$tmp/$1.png" "$out/$1.jpg" <<'PY'
import sys
from PIL import Image
im = Image.open(sys.argv[1]).convert("RGB").resize((960, 540), Image.LANCZOS)
im.save(sys.argv[2], quality=82, optimize=True)
PY
  echo "$1: $(stat -c %s "$out/$1.jpg") bytes"
}

calm() {
  in_session "noctalia msg panel-close >/dev/null 2>&1 || true
    systemctl --user stop 'welcome-shots-*' >/dev/null 2>&1 || true
    mmsg dispatch view,1 >/dev/null 2>&1 || true"
  sleep 1
}

calm
# 1. The bar, with the Control Center open.
in_session "noctalia msg panel-open control-center >/dev/null"
sleep 1.5
shot bar
# Keep the session from locking itself while the rest runs (after the bar
# shot, so the Control Center shows Caffeine off).
in_session "noctalia msg caffeine-enable >/dev/null"
calm

# 2. Finding apps: the launcher.
in_session "noctalia msg panel-open launcher >/dev/null"
sleep 1.5
shot launcher
calm

# 3. Windows and layouts: three windows tiled on workspace 3, and the
# Gimbal Layouts panel open.
in_session "mmsg dispatch view,3 >/dev/null
  systemd-run --user --collect --unit=welcome-shots-a ghostty >/dev/null
  systemd-run --user --collect --unit=welcome-shots-b gnome-calculator >/dev/null
  systemd-run --user --collect --unit=welcome-shots-c ghostty >/dev/null"
sleep 4
in_session "noctalia msg panel-open kyle/gimbal-layouts:panel >/dev/null 2>&1 || true"
sleep 1.5
shot windows
calm

# 4. Gimbal Manager: the Store.
in_session "systemd-run --user --collect --unit=welcome-shots-store gimbal-manager --store >/dev/null"
sleep 4
shot manager
calm

# 5. Gimbal Files.
# Fresh settings folders, so it opens as on a new install (no restored tabs).
# It opens a demo home with a new install's folders, not the VM's own.
in_session "rm -rf /tmp/welcome-files && mkdir -p /tmp/welcome-files/config /tmp/welcome-files/state
  mkdir -p /tmp/welcome-files/home/{Desktop,Documents,Downloads,Music,Pictures,Videos,Public,Templates}
  systemd-run --user --collect --unit=welcome-shots-files \
    -E XDG_CONFIG_HOME=/tmp/welcome-files/config -E XDG_STATE_HOME=/tmp/welcome-files/state \
    gimbal-files /tmp/welcome-files/home >/dev/null"
sleep 4
shot files
in_session "pkill -x gimbal-files || true"
calm

# 6. Updates and going back: Settings → History.
in_session "systemd-run --user --collect --unit=welcome-shots-history gimbal-manager --history >/dev/null"
sleep 4
shot updates
calm
in_session "pkill -x gimbal-manager || true
  noctalia msg caffeine-disable >/dev/null"
du -ch "$out"/*.jpg | tail -1
