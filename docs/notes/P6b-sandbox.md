# P6b: the sandbox run for install commands (Dec 3)

Built by Claude ("Build P6b next"). Scope: `../gimbal-manager-prompts/SCOPE-APPS.md`, P6b.

## What's in it

**The flow on the Apps tab** (`crates/gm-ui/src/sandbox_ui.rs`):
- **An unknown installer** gets "Try this installer in a sandbox?", with Cancel, Copy the command, and **Try it in a sandbox** (the default). With `sudo`, the dialog says the root parts are written down, not run.
- **A known installer's "The vendor's installer"** (P6a) now leads to the same sandbox run instead of copying the command. Its button says **Continue**.
- **The run:** a dialog with a moving bar, the live output, and **Stop**. Runs are limited to 15 minutes.
- **The review** ("Install “uv”?"):
  - what it installs in the home folder: commands, menu entries, other folders with file counts and sizes, and the temporary files in `~/.cache`, which aren't copied;
  - files it would replace;
  - shell start-up file changes, each with its own checkbox, on by default only where you already have that file;
  - what it downloaded, and where each download went;
  - **What Gimbal can't do yet:** the root lines (written down, not run), commands this system doesn't have, and writes outside the home folder;
  - **What it checked**, collapsed;
  - **Tell the script this is** (Gimbal OS, Ubuntu 24.04 or Fedora 42) with **Run again**, plus a hint to try another Linux when the script looked for one and installed nothing;
  - **Details**, holding the script itself and what it printed.
- **Install** copies exactly the reviewed files (never a second run), adds the chosen shell lines in a marked block, and deletes the run.
- **The lists:**
  - "Installed by command": name, file count and date, with Remove;
  - "Found in your home folder": menu entries in `~/.local/share/applications` that Gimbal didn't install, with no Remove.

**The sandbox** (`crates/gm-system/src/sandbox.rs`, bubblewrap, as the user):
- **The home folder:** an empty fake home mounted at the real home's path, so paths written into files and links are already right. It has empty stand-ins for the shell files the real home has (existence only, never their content).
- **The rest of the system, read-only:** `/usr`, `/nix`, `/opt`, `/lib*`, NixOS's `/run/current-system`, and `/etc` entry by entry, so the Linux shown can be swapped in.
  - Hidden: `/home`, `/root`, `/mnt` and the rest of `/run`, including the session bus and the keyring.
  - It shares the network; everything else is unshared, and capabilities are dropped.
- **Fake commands** record what they're asked and act as if it worked:
  - `sudo`, `doas`, `pkexec`, `systemctl`, `service`, `usermod`, `groupadd` and the like;
  - when another Linux is shown, its package tools too (`apt-get`, `dpkg`, `lsb_release`, or `dnf`, `rpm`).
- **Recorded, not faked:**
  - `curl` and `wget` are the real tools, with their links recorded; what they print is kept, up to 1 MB, as the script for Details and P6c;
  - `bash` and `sh` run with `set -x` into the record, which shows what the script checked;
  - a missing command is recorded through bash's `command_not_found_handle`.
- **On NixOS** the sandbox gets `/bin/bash` and `/usr/bin/bash`, so scripts that name them work.

**The record** (`crates/gm-core/src/homeapps.rs`): `~/.local/share/gimbal-manager/commands.json`, schema 1. For each app it holds:
- the command;
- the files and links Gimbal copied;
- the folders Gimbal made, including folders made for a new shell file;
- the shell lines, and whether Gimbal created the file.

Remove deletes those files, takes out the marked blocks, deletes shell files Gimbal created once they're empty, then removes the folders Gimbal made if they're empty. Files the app made later stay.

**Elsewhere:**
- `crates/gm-core/src/sandbox.rs`: the Linux choices, the record's parsing, the trace reader, and the report.
- `examples/gm-sandbox`: a terminal driver for the build VM (`nix build .#gm-sandbox`).
- The Nix package puts bubblewrap, curl, wget and bash on Gimbal Manager's PATH.

**One change from the scope:** fake `apt` and `dnf` exist only when the script is shown another Linux. On Gimbal OS as it is, `command -v apt` has to fail as it really would, or scripts take their apt path on a system that can't follow it. Calls to them are still recorded, as missing commands.

## Checks

- **[observed]** `scripts/check.sh` passes with 64 tests:
  - gm-core 32: the report, download targets, the trace reader, shell blocks and the record;
  - gm-system 3, including a **real bubblewrap run** of a local script shown Ubuntu:
    - the fake home hides the real home's files;
    - the `sudo`, `systemctl` and missing-command records;
    - a refused write to `/usr`;
    - Install copies exactly the files and links and the shell blocks, and skips `.cache`;
    - Remove deletes exactly those, keeps a file made later, and deletes the `.zshrc` and `.config` folders Gimbal made;
  - UI 19, adding:
    - the sandbox offer;
    - the vendor's installer leading to the sandbox;
    - review, install, list and remove;
    - Run again shown Ubuntu;
    - the "Found in your home folder" list.
- **[observed] Broadway, against the fake:** the offer, the review (commands, shell checkboxes, downloads, the root line, the Linux choice), then Install and the "Installed by command" row.
- **[observed] Build VM (NixOS), with real installers and a scratch home** through `gm-sandbox`:
  - **uv** (`astral.sh/uv/install.sh | sh`): finished in about 1 s.
    - It added `uv` and `uvx` and lines for `.bashrc`, `.profile`, `.zshrc` and fish.
    - After Install, `uv --version` ran (0.13.12).
    - Remove left only the original `.bashrc`, unchanged.
  - **OpenCode** (`opencode.ai/install | bash`): finished in about 2 s.
    - After Install, `opencode --version` gave 1.19.6.
    - Remove took it out.
  - **Docker** (`get.docker.com | sh`):
    - as Gimbal OS it stops with "Unsupported distribution 'nixos'", after reading `/etc/os-release` and `lsb_release`;
    - shown Ubuntu 24.04 it takes its apt path, and all 8 root lines are recorded, none run: the apt repository and key, `docker-ce` and its plugins, and `systemctl enable --now docker`. This is P6c's input.
  - The VM's test folders were deleted afterwards.
- **Real installers never run on Kyle's desktop.** A sandboxed run of a downloaded installer was refused there, so real installers run only in the build VM. The desktop tests use a local script.

## Not done

- **On the laptop:** a real run from the app (the build VM was driven from a terminal).
- **The review dialog's width** is libadwaita's alert width. Long reports scroll; a full-size window may suit P6c's side-by-side list better.
- **P6c:** the root lines are recorded but not translated yet.
