# P6c3a: the assistant, through chat APIs (Dec 3)

Built by Claude ("Build P6c3 next"). Scope: `../gimbal-manager-prompts/SCOPE-APPS.md`, P6c3. Split into three parts:
- **P6c3a:** this one.
- **P6c3b:** the signed-in agent command-line tools.
- **P6c3c:** your own recipes.

## What's in it

**Settings → Assistant** (`crates/gm-ui/src/assistant_page.rs`):
- **Off until turned on.**
- **Provider:** Claude (Anthropic API), ChatGPT (OpenAI API), or a local or other OpenAI-compatible server (Ollama, Lemonade, llama.cpp, LM Studio).
- **Model:** for Claude it starts as `claude-opus-5-5`; the others have no default and must be chosen.
- **Server address:** for the compatible kind only.
- **API key:**
  - saved to the desktop keyring through `secret-tool`, on its standard input;
  - the field is emptied straight away;
  - "A key is saved", with Forget.
- **The privacy line:** "This stays on this computer" for 127.0.0.1, localhost or ::1. Otherwise: "The script and what the sandbox recorded are sent to HOST. No personal files are sent."
- Settings are saved in `~/.config/gimbal-manager/assistant.json`, which never holds the key.

**In the review**, under "What Gimbal can't do yet" (lines the fixed translator couldn't settle):
- **With the assistant on:** an **Ask the assistant** button and the privacy line. With it off: where to turn it on.
- **Asking does five things:**
  1. Looks up each unknown apt package (and its stem: no `lib`, `-dev`, ABI number) and each missing command in Gimbal's own nixpkgs, with `nix search` against the system registry.
  2. Sends the lines, Gimbal's recipes, the candidates, what the script checked, and the script (cut to 40 KB).
  3. Gets back a list of fixed actions: `recipe`, `package`, `library`, `not_needed` or `unsupported`. The output is forced to a JSON schema.
  4. **Checks every recipe and package**, with `nix eval` on `meta`, which builds nothing:
     - a made-up recipe, a missing package, an unfree one or a broken one is shown greyed out with the reason;
     - the rest get checkboxes, on by default.
  5. Install adds the checked recipes as recipe jobs, and the packages and libraries to the install command's `translated` entry.

**gimbald `InstallTranslated`** now also takes `packages` and `libraries` (nixpkgs attributes):
- each is checked again with the real `nix eval` (exists, free, not broken) before `apps.json` is touched;
- plain names only (`assistant::plain_attr`).

**gimbal-nix `apps.nix`** puts these on the system or into nix-ld, and refuses missing ones. Unfree ones also fail the build, since unfree software isn't allowed.

**How the request is sent** (`gm-system/src/assistant.rs`):
- `curl`, with the headers (including the key) read from its standard input, and the body (the script, no key) in a private 0600 file that's deleted afterwards. The key is never on a command line, in a file or in the environment.
- **Claude:**
  - `anthropic-version: 2026-10-21`;
  - `output_config.format` json_schema, `max_tokens` 16000;
  - for Opus 5.5, Sonnet 5.5 and Fable 5.x, the server-side fallback (`fallbacks: "default"` plus its beta header);
  - refusals and cut-off answers read plainly.
- **OpenAI and compatible servers:** `response_format` json_schema with strict mode. A reply wrapped in ``` is read too.
- A service's own error message is passed on.

**Other changes:**
- The Nix package adds `libsecret` (for `secret-tool`) to the app's PATH.
- The `gm-assistant` driver gains `search`, `check` and `ask`.
- `gm-apps` gains `install-attrs`.

## Changed from the scope

- **The lookup isn't the model's tool.** Gimbal looks candidates up first and sends them with the request:
  - every provider gets them, including the command-line tools (P6c3b), which can't take a custom tool;
  - no tool-calling loop is needed.

  The model may still name something else, and Gimbal checks it the same way.
- **`nix search` rather than a nix-index database.** It searches Gimbal's own pinned nixpkgs, and needs nothing new on the system. A "which package has this file" search is left for later.

## Checks

- **[observed]** `scripts/check.sh` passes with 88 tests:
  - gm-core 44: settings, where requests go, search words, requests (schema, fallback, key only in the header), replies from each provider, attribute names;
  - gm-system 5, including two against a one-shot local HTTP server:
    - the key arrived only as `Authorization: Bearer …`, never in the body;
    - the body had the model, the message and the schema;
    - the body file was deleted;
    - a service error reads plainly, and there's no key header when there's no key;
  - gimbald 11: the assistant's picks checked against a fake `nix eval`. Unfree, broken, made-up and code-like names are all refused, and nothing is written;
  - UI 26:
    - the Assistant page: off by default; the key saved and the field emptied; Forget; switching provider resets the model; local servers;
    - a review with the assistant on: the request carries the lines and the lookups; an unfree package and a made-up recipe are left out; the checked ones install with the rest;
    - with it off, there's no button.
- **[observed] Build VM, against the real Nix:**
  - **`gm-assistant search nginx`:** 1.9 s, with nginx 1.30.8 first. `search ripgrep`: 0.8 s.
  - **`check`:** `nginx` free; `vscode` not free; a made-up name and `x; rm -rf /` both come back as none.
  - **gimbald `install-attrs command-web web nginx`:** checked with the real `nix eval`, and built a system with `nginx` in 11 s. `vscode` was refused as not free, and a made-up name as missing. Remove took `nginx` out.
  - The VM's test folders were deleted afterwards.
- **[observed] Broadway:** the Assistant page, and the review with the "Ask the assistant" button and its privacy line. Clicking inside the dialog doesn't work in Broadway, so the suggestions list is covered by the UI test.

## Not done

- **A real model hasn't answered yet.** Every test used a local stand-in. Trying one needs your choice, because each option has a cost:
  - your Claude or OpenAI key (billed);
  - a local model through Strata or Ollama (loads a model into memory).
- **P6c3b:** agent CLIs.
- **P6c3c:** saved recipes.
- **P6c4:** the test set.
