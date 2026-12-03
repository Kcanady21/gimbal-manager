# P6a: install commands with a NixOS version (Dec 3)

Built by Claude (Kyle: "go ahead and get started" on P6). Scope:
`../gimbal-manager-prompts/SCOPE-APPS.md`, P6a / A11.

## What's in it

- **Apps tab, "Install from a command…":** paste the install command from a
  web page (`curl -fsSL https://claude.ai/install.sh | bash`) or just its
  link. Check stays disabled until there's a link. Nothing is downloaded or
  run.
- **gm-core `command`:**
  - `parse`: the links, whether it pipes into a shell (even through `sudo`
    or a full path), and whether it uses `sudo`/`doas`;
  - `normalize`: no scheme, `www.`, query or trailing `/`; the host
    lowercased;
  - `matches_key`: whole path parts only, so `astral.sh/uv` matches
    `astral.sh/uv/install.sh` but not `astral.sh/uvx` or
    `claude.ai/install.sh.evil`.
- **gm-core `nixindex`:** a `commands` section, `for_command` (the longest
  key wins), `by_attr` over both sections, and the `selfUpdating` flag.
- **A known installer** gets the NixOS choice screen:
  - "“Claude Code” is available from NixOS", with the NixOS version
    recommended;
  - "The vendor's installer": installs into the home folder, says whether it
    updates itself (usually sooner than NixOS), and for now copies the
    command for a terminal; the button reads "Copy the command";
  - a `sudo` warning when the command uses it.
- **An unknown installer:** "Gimbal doesn't know this installer yet".
  - It says a later Gimbal Manager will run it in a sandbox first (P6b).
  - It says which installers usually work in a terminal (home-folder ones)
    and which don't (sudo/apt).
  - It mentions sudo when the command uses it.
  - "Copy the command".
- **gimbald:** unchanged. It accepts any attribute in the index, which now
  includes the commands.
- **gimbal-nix e46ca33:** `lib/install-commands.nix` lists 29 installer links
  (Claude Code, OpenCode, Cursor CLI, Amp, Aider, Goose, uv, Bun, Deno,
  rustup, pnpm, Volta, fnm, Pixi, Poetry, mise, elan, Zed, Starship, Oh My
  Posh, Atuin, chezmoi, direnv, zoxide, flyctl, Railway, rclone).
  - `apps.nix` adds them to the index and accepts their attributes.
  - Installers that set up a service (Ollama, Tailscale, Docker, k3s) wait
    for P6c.

## Checks

- **[observed]** `scripts/check.sh` passes with 52 tests:
  - gm-core 25 (command parsing, normalizing, matching, the index's
    commands);
  - UI 16 (a known installer installs its NixOS version; choosing the
    vendor's copies the command and installs nothing; an unknown one says so
    and mentions sudo).
- **[observed] Build VM, end to end** (installed-style config, gimbald in
  session test mode, the real nix-store, a build-only rebuild):
  - the built index has 29 commands; Claude Code is there at 2.1.331, marked
    unfree and self-updating;
  - `install-nixpkgs claude-code claude.ai/install.sh` installed it in 15 s,
    with only that unfree package allowed, and `sw/bin/claude` was there;
  - `apps.json` records `insteadOf: claude.ai/install.sh`;
  - remove took it out.

## Order of pushing

- gimbal-nix e46ca33 can go out on its own: Gimbal Manager 0.2.0 ignores the
  index's new `commands` section.
- Nothing uses it until a Gimbal Manager release with this tab.

## Next

- **P6b:** the sandbox run for unknown installers.
- **P6c:** the translation layer, with the agent providers.
