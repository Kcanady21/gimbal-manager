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

## Dec 4: Brave Origin, one script for two apps

Kyle pasted Brave Origin's command on the laptop. "Install from a command…"
didn't know it, ran it in the sandbox, offered to show it Ubuntu, got one
step further, then didn't know what to do.

- **The command** (brave.com/origin/linux, checked Dec 4):
  `curl -fsS https://dl.brave.com/install.sh | FLAVOR=origin sh`. The beta
  and nightly pages add `CHANNEL=beta` / `CHANNEL=nightly`. Plain Brave is
  the same link without `FLAVOR`.
- **What the script does** (read in the build VM): on apt systems it writes
  Brave's keyring to `/usr/share/keyrings`, `brave-browser.sources` to
  `/etc/apt/sources.list.d`, runs `apt-get update` and
  `apt-get install -y brave-$FLAVOR` (`brave-origin`), all with sudo.
  Otherwise dnf/zypper/pacman/rpm-ostree, or "Could not find a supported
  package manager", which is what NixOS gets. Nothing goes into the home
  folder.
- **Why the NixOS version, not a vendor `.deb` download:** nixpkgs (Gimbal's
  pin 8ce6465) has `brave-origin` 1.100.59 (free licence, same version line
  as Brave's repo, 1.100.62). That is the P6a design: a known installer
  link goes to the choice screen with the NixOS version recommended, and it
  updates with Gimbal OS. Downloading the vendor's `.deb` from Brave's apt
  repository would need a new download path in Gimbal Manager (apt index,
  signature check) for an app NixOS already packages; it's only worth it
  for an app nixpkgs lacks.
- **One link, two apps:** keys can now carry `NAME=value` words
  (`"dl.brave.com/install.sh FLAVOR=origin"`), and an entry lists the
  variables its script reads with their defaults (`vars = { FLAVOR =
  "browser"; CHANNEL = "release"; }`). A command matches when each variable
  it sets (or the default) equals the key's (or the default), so
  `| FLAVOR=origin sh` is Brave Origin, `| sh` is Brave, and
  `CHANNEL=beta` or `nightly` matches neither (NixOS has only the release
  channel) and goes to the sandbox as before. `command::parse` now collects
  `NAME=value` words (`Parsed::vars`) and skips them when deciding whether a
  command pipes into a shell (`| FLAVOR=origin sh` didn't count as one).
- **`distro = "ubuntu"`** on an entry: the vendor's script installs with
  Ubuntu's package manager, so the choice screen says so ("Adds the vendor's
  package source for Ubuntu and installs from it as root…") and choosing it
  starts the sandbox as Ubuntu. Its recorded apt lines now translate in
  full: the keyring and sources lines are "not needed" (P6c2), and gimbal-nix
  maps `brave-origin` and `brave-browser` in `lib/deb-programs.nix`.
- **The `.deb` itself:** gimbal-nix adds `brave-origin` to
  `lib/deb-nixpkgs.nix`, so opening Brave Origin's `.deb` offers the NixOS
  version too.
- **Order:** a Gimbal Manager older than this treats the plain
  `dl.brave.com/install.sh` key as Brave whatever `FLAVOR` says (it ignores
  `vars`), so gimbal-nix's Brave entries go out with this release.
