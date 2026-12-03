# P6c1: verified recipes (Dec 3)

Built by Claude ("Scope and build P6c"). Scope: `../gimbal-manager-prompts/SCOPE-APPS.md`, decision A12 and P6c1. P6c is split into P6c1 (this), P6c2 (the fixed translator and the nixpkgs lookup), P6c3 (the agent providers) and P6c4 (the test set).

## The idea

Gimbal Manager never decides *how* to change the system:
- It adds `{ "id": "docker", "users": ["kyle"] }` to `apps.json`.
- A NixOS module that gimbal-nix ships says what that means.
- The rebuild works out the change.
- Remove deletes the entry, and the next rebuild leaves the change out.

## What's in it

**gimbal-nix:**
- **`recipes/index.nix`** (data), one entry per recipe:
  - the name and a one-line summary;
  - the changes, in plain words;
  - the install links it stands for;
  - the Debian/Fedora packages it provides;
  - the recorded lines it covers;
  - the Linux to show its script.
- **`recipes/docker.nix`:** `virtualisation.docker.enable` and `users.groups.docker.members`. It never touches `users.users`, so a recipe can't create or change an account.
- **`recipes/tailscale.nix`:** `services.tailscale.enable`, with `extraSetFlags = [ "--operator=<first user>" ]` so `tailscale up` needs no sudo.
- **`apps.nix`:**
  - reads `apps.json`'s new `recipes` list (schema 1, additive);
  - sets `gimbal.recipes.<id>.users`;
  - refuses unknown ids with an assertion;
  - adds the recipes to the index Gimbal Manager reads.

**gimbald** (`InstallRecipe(s id, s instead_of)`):
- **Which account:** comes from the bus (`GetConnectionUnixUser`, then `getent passwd`), never from the arguments. Only plain account names are accepted, and root is refused, because the name ends up in the Nix configuration.
- **Which recipes:** only ids in the index.
- **Rollback:** `apps.json` is put back if the rebuild fails.
- **`Remove(id)`** also takes the caller off a recipe; the entry goes with its last user. Removing a `.deb` or a NixOS app still needs no account.
- The NixOS module puts `getent` on gimbald's PATH.

**gm-core:**
- **`apps.rs`:** `RecipeApp`, `add_recipe_user` and `remove_recipe_user`.
- **`nixindex.rs`:** `Recipe` and `recipe_for_command` (the longest matching link wins).
- **`translate.rs`:** sorts each recorded system line into one of three verdicts:
  - **a recipe:**
    - a package-install line counts only when every package on it is the recipe's or a base one;
    - other lines count when they match one of the recipe's `covers` entries;
  - **not needed on Gimbal OS:** package-list refreshes, repository and key setup, base packages, sudo checks;
  - **unknown.**

**The Apps tab:**
- **A pasted link a recipe stands for** (`get.docker.com`) opens "Set up “Docker” the Gimbal way?". It lists the changes and a note on why the vendor's installer can't do it here. The buttons are **Set up**, **Try the vendor's installer** (the sandbox, shown the recipe's Linux) and Cancel.
- **The sandbox review** gains a "Changes to the system" section:
  - each recipe, with a checkbox and its changes;
  - "The script's N lines these replace" and "Not needed on Gimbal OS", both collapsed;
  - "What Gimbal can't do yet" now holds only the unknown lines.
  - The heading and button say "Set up Docker?" / **Set up** when the run left no files.
- **Install** runs the chosen recipes through gimbald one after another (password, rebuild), and copies the home-folder files only once they all worked. A failure stops there, and the run is deleted.
- **The list:** recipes show in "Installed by you" ("Gimbal recipe · set up for kyle"), with Remove.
- **`gm-apps`** gains `install-recipe ID [INSTEAD-OF]`.

## Checks

- **[observed]** `scripts/check.sh` passes with 72 tests:
  - gm-core 36:
    - Docker's real 8 recorded lines: 5 come out as Docker and 3 as not needed;
    - a mixed `apt-get install docker-ce nginx` stays unknown;
    - pinned versions, `usermod`, `apt-key`, `sudo -v`;
    - links that only look like `get.docker.com.evil`;
  - gimbald 9: a recipe is set up for the caller (from the bus), a repeat says so, an unknown id is refused, and Remove;
  - UI 22: the link's recipe offer; recipe first then files; a recipe-only run, where unticking it disables the button.
- **[observed] Build VM, end to end.** The setup: an installed-style config built against these working copies, gimbald in session test mode, the real Nix, building but never switching.
  - The index lists both recipes.
  - **`install-recipe docker get.docker.com`** finished in 13 s. The built system has `docker.service` and `docker.socket`, the users spec lists the `docker` group with member `kyle`, and `apps.json` records it for kyle.
  - **Tailscale** finished in 11 s. `tailscaled-set` runs `--operator=kyle`.
  - **`rootkit`** was refused ("isn't one of Gimbal's recipes").
  - **Removing Docker:** no Docker service and no docker group in the built system. Removing Tailscale also worked.
  - **gimbald's NixOS VM test** (`checks.gimbald`) passes with the new PATH.
  - The VM's test folder was deleted afterwards.
- **[observed] Broadway, against the fake:**
  - the recipe offer;
  - Try the vendor's installer, leading to a review with Docker as a recipe, the replaced and not-needed lines collapsed, and only `sudo cp demo /usr/local/bin/demo` left unknown.

## Not done

- **A real switch and the polkit prompt** happen only on the laptop or the next ISO. The build VM builds without switching.
- **Docker's group change** reaches a session only at the next login, like any group change. The message could say so.
- **P6c2–P6c4** are next: the package map and the lookup, the agent providers, and the test set.
