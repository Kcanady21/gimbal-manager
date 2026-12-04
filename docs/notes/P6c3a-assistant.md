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

## A real model: Hy4-Flash on Maya (Dec 3, Kyle's choice)

Maya started Hy4-Flash (Maya-L, both cards) in 5½ minutes, serving the OpenAI-compatible API on 127.0.0.1:8080 with model `hy4-flash`. The build VM reached it through its host address (10.0.2.2) and ran `gm-assistant ask-full`, which does exactly what the review does: look up, ask, check.

**The test input:** six lines written for the test (not a vendor's script):
- `apt-get install nginx postgresql-16`;
- `apt-get install libvips42 libheif1`;
- `usermod -aG docker`;
- `systemctl enable --now nginx`;
- `mv demo /usr/local/bin/demo`;
- `apt-get install acme-vendor-agent`.

**[observed] Results:**

| Run | Time | Answer |
|---|---|---|
| Model's own thinking (High) | 358 s | Good, except `postgresql-16` → `postgresql`, which is 18.7: the wrong major version. The lookup had never offered `postgresql_16`. |
| Thinking "low" | 360 s | Version right (`postgresql_16`, 16.16). On this prompt "low" saved nothing. |
| Thinking "none" | 21 s | The same list, but `systemctl enable --now nginx` was called "not needed". That's wrong: installing nginx doesn't start it. |
| Thinking "none", after the fixes below (two runs) | 31 s, 12 s | All right: nginx and `postgresql_16` as packages; vips and libheif as libraries; the Docker recipe; the service line, the binary copy and the unknown vendor package unsupported. Every package passed the check. |

**Fixed from these runs:**
- **Version-aware search words:** `postgresql-16` also searches `postgresql_16`, and `python3.12` also searches `python3_12`. Top-level packages rank above ones inside a set (`postgresql16Packages.age`).
- **The instructions say:**
  - match a Debian name's version;
  - installing a package never starts a service or changes groups, so `systemctl`, `service` and `usermod` lines are unsupported unless a recipe covers them.
- **A "Thinking" setting:** a little (`reasoning_effort` "low", Claude's `effort` "low"), none (`reasoning_effort` "none"; Claude can't turn thinking off, so it gets "low"), or the model's own. A local server starts at none; the APIs start at a little.
- **The review shows a running clock** while it waits.
- **"Not needed" from the assistant** is labelled as its opinion ("Gimbal hasn't checked that"), since nothing is applied for it.

**Afterwards:** Maya was left running for Kyle to decide. It holds about 17 GB on each card.

## Qwen 3.6 35B-A3B on Strata (Dec 3, Kyle's choice: "a more accessible model")

- **Setup:** Unsloth's UD-Q4_K_XL (22.9 GB), downloaded with Strata's own setup and served by Strata's headless llama-swap on 127.0.0.1:8040 (model `qwen3.6-35b-a3b-ud-q4_k_xl`). It runs on the AI card only, with most experts in RAM. Details are in `~/Documents/01.) Linux Script Notes/strata-headless-llama-swap.md`.
- **The test:** the same six lines and the same `gm-assistant ask-full` from the build VM.

**[observed] Results:**

| Run | Time | Answer |
|---|---|---|
| No thinking (`reasoning_effort` "none"), run 1 | 5.5 s | All right: nginx and `postgresql_16` as packages; vips and libheif as libraries; the Docker recipe; the other three unsupported. Every package passed the check. |
| No thinking, run 2 | 5.1 s | The same. |
| Thinking "low" | 52 s | Packages and libraries right, but it called the `usermod` line unsupported instead of the Docker recipe. That's cautious, not harmful. |

**What this says:**
- **No thinking is the right default for local models.** It's the fastest, and with these instructions it was also the most accurate on both models.
- **The model most people run locally is enough** for this job: matching names against a looked-up list.
- **The AI card was left with only ~0.37 GB free** while Qwen 3.6 was loaded, because Strata's engine for it ignores the memory reserve. It was unloaded right after.

## Worst case: small models through Lemonade (Dec 3, Kyle's choice)

- **Files:** Gemma 4 E4B and Qwen 3.5 9B from Unsloth on Hugging Face, each as Q4_K_M and UD-Q8_K_XL. They're on the SN530 (`/mnt/nvme-storage/models/`), served by Lemonade (`extra_models_dir`), API on 127.0.0.1:13305/api/v1.
- **The test:** the same six lines, run from the build VM.

**[observed] First round:**

| Model | No thinking | Low thinking |
|---|---|---|
| Gemma 4 E4B Q4 / UD-Q8 | 7–16 s. Every package right, but in 4 of 6 runs the libraries were called programs. It never used the Docker recipe, and twice called `usermod` and `systemctl` "not needed". Once it quoted a line from the script (`"$USER"`) rather than the one sent. | 19–21 s. Right, but no Docker recipe. |
| Qwen 3.5 9B Q4 / UD-Q8 | 7–19 s. Mostly right, with libraries called programs. Once it invented a `demo` package, which the check refused. Once it put "nginx postgresql_16" in one value, which was refused, so both were lost. **Twice it gave the Docker recipe for `sudo mv demo /usr/local/bin/demo`.** That passes the existence check, and would have turned Docker on for an unrelated line. | 149–164 s. All right. |

**Fixed (`assistant::settle`, `recipe_mentioned`, `looks_like_library`):**
- **Library hint:** lookups mark Debian names that look like runtime libraries (`libvips42`, `libheif1`), and a "package" answer for a line whose every apt package is such a library becomes a "library".
- **Several names in one value** become one entry each.
- **A line quoted differently** goes back to the line Gimbal sent, when exactly one sent line holds all its words.
- **Recipe picks:** the assistant's recipe starts **unticked** unless the line mentions it (the recipe's id, name or one of its packages), with a note to tick it only if you're sure. Gimbal's own matcher already took every line a recipe covers, so the assistant's recipe picks are guesses.

**[observed] Second round, all four models, no thinking, twice each (7–16 s):**
- The libraries came out as libraries in all 8 runs.
- The Docker recipe appeared only on the `usermod … docker` line.
- Qwen 3.5 9B still sometimes rewrote lines (now mapped back), and once left most lines out. Those stay "can't set up yet", which is harmless.

**What this says:** with Gimbal's checks and tidying, even a 4B-class model gives a usable, safe list in seconds. The checks matter more as the model gets smaller.

## The 22-line scored test (Dec 3)

A larger test set with expected answers and a scorer, now in `tests/assistant-bench/`. Its README has the full table.
Rounds two and three found and fixed more lookup gaps:
- `libpq5` now also searches `libpq`;
- `python3.12` searches `python312`;
- `postgresql-client-16` searches `postgresql_16`;
- `redis-server` and `tesseract-ocr` search their first word;
- up to 10 candidates per term, 3 per search word;
- nixpkgs' internal `tests.` attributes are dropped.

`settle` also maps the script's spelling of a line (`"$USER"` for `kyle`) back to the recorded one, and the instructions now say a shared first word doesn't make it the same software.

**[observed] Final round:**
- **Qwen 3.6 35B-A3B (Strata):** 22 of 22 in all three runs, 12.5 s each.
- **Gemma 4 12B:** 19–20.
- **Gemma 4 E4B:** 11–18.
- **The Gemma models make the same two harmful picks almost every run.** Both pass Gimbal's check because the packages exist:
  - `acme-sh` for `acme-vendor-agent`;
  - `zmqpp` for `libzmq5`.

  A rule can't block them without blocking good picks (`redis` for `redis-server` looks the same), so the review is the safeguard there.

**[observed] One card vs two:** Lemonade's llama.cpp had spread each Gemma model over both cards. On the AI card alone, scores are the same within run-to-run noise, and times drop:

| Model | Two cards | AI card only |
|---|---|---|
| Gemma 4 E4B Q4 | 19–26 s | 11–13 s |
| Gemma 4 E4B UD-Q8 | 22–32 s | 15–26 s |
| Gemma 4 12B | 34–48 s | 24–34 s |

Set with `lemonade config set "llamacpp.vulkan_args=--split-mode none --main-gpu 1"`, since Lemonade reserves `--device`. **Vulkan numbers the cards the other way round from ROCm:** Vulkan1 is the AI card (03:00.0), Vulkan0 the display card.

**What it means for Gimbal:**
- **Qwen 3.6 35B-A3B is the model to recommend** for local use. It was perfect and fast.
- **Gemma 4 12B is usable.** The 4B-class models get most packages right, but more often need the user to untick something.
- **Name search has a limit:** some answers (`zeromq` for `libzmq5`) need a "which package has this library file" search. That's the nix-index lookup left for later.

## Not done

- **Claude or ChatGPT** haven't been tried for real (each needs a billed key). Hy4-Flash on Maya and Qwen 3.6 on Strata have.
- **Possible improvement:** show each package's nixpkgs description beside the assistant's pick, so a wrong one (`acme-sh`) is easier to spot.
- **P6c3b:** agent CLIs.
- **P6c3c:** saved recipes.
- **P6c4:** the test set.
