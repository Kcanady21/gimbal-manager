# Gimbal's bar tiles are gimbal/…, not kyle/gimbal-… (Kyle, Dec 25)

Kyle: "One thing I don't like though is that the plugin says
kyle/gimbal-workspaces:bar", then "Rename all four".

Noctalia (5.8.0, `widget_add_popup.cpp`) prints a widget's id under its name
in the bar's Add widget list, for its own widgets too, so the id is what a
person reads.

| Was | Is |
| --- | --- |
| `kyle/gimbal-displays` | `gimbal/displays` |
| `kyle/gimbal-exit-node` | `gimbal/exit-node` |
| `kyle/gimbal-layouts` | `gimbal/layouts` |
| `kyle/gimbal-workspaces` | `gimbal/workspaces` |

- **Gimbal Manager:** `exit_nodes::PLUGIN_ID` (Tailscale → Show on the top
  bar), its tests, `scripts/welcome-screens.sh`.
- **gimbal-nix `70370e5`:** the manifests, `gimbal.toml`, the two tiles that
  open their own panel, the login check. The plugin **folders** are renamed as
  well: `PluginManager::enable` reads `<source>/<second half of the id>/
  plugin.toml`. With the old folder names the default bar would load, but
  turning a plugin on (Settings, or Manager's switch) would fail.
- The lane names (`gimbal-workspaces`, `exit-node`, `layouts`,
  `displays`) stay.

**Release both together:** an older Manager enables an id that is gone.

## Bars saved before this

A person's own Noctalia settings keep the old ids, so the tiles leave the bar.
Gimbal doesn't write those settings (D17). Kyle runs this once on each of the
two machines, after updating; Noctalia watches the file and reloads:

    sed -i 's#kyle/gimbal-#gimbal/#g' ~/.local/state/noctalia/settings.toml

Tried on a scratch copy of the desktop's settings with `noctalia config
validate` and `export merged`: every tile back in its place, only the ids
changed.

## Checked

- `noctalia plugins lint`: 0 errors, 0 warnings.
- `checks.x86_64-linux.rolling-noctalia` (VM, first login of a new person):
  passed. `gimbal/displays`, `gimbal/layouts` and `gimbal/workspaces` load, the
  workspace numbers are on the bar (screenshot), and `noctalia msg plugins
  enable gimbal/exit-node` loads it.
- `scripts/check.sh`: passed, 1,559 tests, private display.

Not checked: the two real machines, and Manager's own switch clicked against a
running Noctalia (the command it sends is the one the VM ran).

## Released

Dec 25, 2026 as Gimbal Manager 0.79.1 (Kyle: "Release 0.79.1"): tag `v0.79.1` at
`9d5cbd4`, gimbal-nix main = stable = `c5a76cf`, package cache `523bd4b` (15 paths,
verified). check.sh passed on the release commit (1,559 tests), Kyle's system built,
all 26 gimbal-nix checks passed.
