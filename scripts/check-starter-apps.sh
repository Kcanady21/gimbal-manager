#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# check-starter-apps.sh: every app the welcome offers
# (crates/gm-core/src/starter_apps.rs) can be installed from where it says.
# Run on Gimbal OS (no root, no build VM) before a release that changes the
# list, gimbal-nix's recipes or its nixpkgs pin.
#
# - NixOS apps and recipes: gimbal-nix's checks/apps.sh evaluates each one as
#   an installed system would build it (unfree names included), then all of
#   them in one system. M29 only checked that the names existed; on Kyle's
#   desktop (Dec 9) Discord, RStudio and Zotero then stopped the welcome's
#   installs.
# - Flathub ids: `flatpak remote-info`.
# - .deb sources: the apt repository's index, the GitHub release, or where
#   the "latest" link leads.
# - Install commands: the script's link answers.
#
# Exits 1 if anything fails. GIMBAL_NIX names the gimbal-nix checkout
# (default: ../gimbal-nix beside this repository).
set -uo pipefail
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
src="$here/crates/gm-core/src/starter_apps.rs"
gimbal_nix="${GIMBAL_NIX:-$here/../gimbal-nix}"
status=0
fail() { echo "FAIL    $*"; status=1; }

# Entries span lines; join them to read their sources.
joined=$(tr -d '\n' < "$src" | sed 's/  */ /g')

echo "== NixOS apps and recipes (gimbal-nix checks/apps.sh)"
attrs=$(grep -o 'Nixpkgs("[^"]*")' "$src" | sed 's/Nixpkgs("\(.*\)")/\1/' | sort -u)
for r in $(grep -o 'Recipe("[^"]*")' "$src" | sed 's/Recipe("\(.*\)")/\1/' | sort -u); do
  grep -q "^  $r = {" "$gimbal_nix/recipes/index.nix" || fail "recipe $r isn't in gimbal-nix's recipes/index.nix"
done
# shellcheck disable=SC2086
"$gimbal_nix/checks/apps.sh" $attrs || status=1

echo "== Flathub"
for f in $(grep -o 'Flathub("[^"]*")' "$src" | sed 's/Flathub("\(.*\)")/\1/' | sort -u); do
  if flatpak remote-info flathub "$f" > /dev/null 2>&1; then echo "ok      $f"; else fail "$f isn't on Flathub"; fi
done

echo "== .deb sources"
while IFS='|' read -r repo dist comp pkg; do
  url="$repo/dists/$dist/$comp/binary-amd64/Packages"
  [ -n "$comp" ] || url="$repo/$dist/Packages"
  index=$(curl -fsSL "$url" 2>/dev/null || true)
  if grep -q "^Package: $pkg\$" <<< "$index"; then echo "ok      $pkg ($repo)"; else fail "$pkg isn't in $url"; fi
done < <(grep -oE 'DebApt\( *"[^"]*", *"[^"]*", *"[^"]*", *"[^"]*"' <<< "$joined" \
  | sed -E 's/DebApt\( *"([^"]*)", *"([^"]*)", *"([^"]*)", *"([^"]*)"/\1|\2|\3|\4/')
while IFS='|' read -r repo asset; do
  re=$(sed 's/[.]/\\./g; s/\*/.*/g' <<< "$asset")
  release=$(curl -fsS "https://api.github.com/repos/$repo/releases/latest" 2>/dev/null || true)
  if jq -e --arg re "^$re\$" '[.assets[].name | select(test($re))] | length > 0' <<< "$release" > /dev/null 2>&1; then
    echo "ok      $repo ($asset)"
  else
    fail "$repo has no $asset in its latest release"
  fi
done < <(grep -oE 'DebGitHub\( *"[^"]*", *"[^"]*"' <<< "$joined" \
  | sed -E 's/DebGitHub\( *"([^"]*)", *"([^"]*)"/\1|\2/')
while read -r url; do
  end=$(curl -fsSIL -o /dev/null -w '%{url_effective}' "$url" 2>/dev/null)
  case "$end" in
    *.deb) echo "ok      $url -> ${end##*/}" ;;
    *) fail "$url leads to '$end', not a .deb" ;;
  esac
done < <(grep -oE 'DebLatest\( *"[^"]*"' <<< "$joined" | sed -E 's/DebLatest\( *"([^"]*)"/\1/')

echo "== Install commands"
for u in $(grep -o 'Command("[^"]*")' "$src" | grep -o 'https://[^ "|]*' | sort -u); do
  if curl -fsSIL -o /dev/null "$u"; then echo "ok      $u"; else fail "$u doesn't answer"; fi
done

exit $status
