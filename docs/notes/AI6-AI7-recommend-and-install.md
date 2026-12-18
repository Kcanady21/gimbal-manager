# AI6 + AI7: Recommended for this computer, and Install a model

Brief: `gimbal-manager-prompts/AI6-AI7-recommend-and-install.md` (Dec 17,
2026), on 0.64.0 (`55d3d53`). Built by Claude, Dec 17, 2026 (Kyle: "Build
AI 6 & 7"). Gimbal Manager only (no gimbal-nix change; one is named below
for later).

## What was built

### gimbal-ai (library)

- **`data/recommendations.json`** (schema 1, dated 2026-12-17): the scope's
  tier table with each pick pinned to a Hugging Face repo, a **commit** and
  its exact files and sizes (Maya picks name Maya's model instead). Compiled
  in with `include_str!`.
- **`recommend.rs`**: the table's types; `Computer::read` (RAM from
  `/proc/meminfo`, cards from `memory::free` with their `display` flag, the
  processor and AVX2 from `/proc/cpuinfo`, the battery); `choose` (the rules
  below); the why line ("123 GB of memory and two graphics cards with 40 GB
  together", "an 8 GB graphics card"); `fit` / `fit_words` for Install a
  model's rows; a dependency-free `days_of` for the table's age.
- **`hf.rs`**: `parse_ref` (links with `/tree/`, `/blob/`, `/resolve/`,
  `hf.co`, `owner/name`; refuses datasets, spaces, other sites and `..`),
  `entries` from a tree answer (LFS sizes), `next_link`, `rows` (one per
  GGUF quantization, split parts joined, MTP/draft/imatrix/mmproj not rows,
  one picture reader attached, F16 first; a safetensors repo as one "Full
  model" row), `folder_name`, `Repo`, `nothing_usable`. Google's
  `E2B_q4_0` names are read too.
- **`settings.rs`**: `hide_recommendation`. **`dirs.rs`**: `downloads()`.

### The director

- **`director/download.rs`**: `recommend`, `hf.repo`, the download jobs
  (`models.download`, `.pause`, `.resume`, `.cancel`, `models.downloads`),
  `downloads.json` and its restore, `stop_all` on shutdown. One `hf
  download` per file, progress from the bytes on disk, the stall retry
  without Xet, the plain-words failures, the clean-up of `hf`'s leftover
  `.incomplete` copies, the rescan, the starting context and the quick
  calibration with `apply: true` after a download.
- **`mod.rs`**: `Endpoints.hf` (`GIMBAL_AI_HF_URL`), `World.hf_program`
  (`GIMBAL_HF`), `Config.stall_after` (2 min) and `download_poll` (1 s),
  `Director.downloads`, `settings_now`, `engine_installed`,
  `forget_tool_key`, `settings.set {"hide_recommendation"}`.
- **`control.rs`**: the seven methods. **`main.rs`**: `gimbal-ai recommend
  [--json]`, `gimbal-ai downloads [--json]`.
- **`docs/director.md`**: **Recommendations and installs (AI6, AI7)**.
- **`nix/gimbal-ai.nix`**: `GIMBAL_HF` = `hf` from
  `python3.withPackages [huggingface-hub hf-xet]` (the system's nixpkgs).

### Gimbal Manager

- **`gm-ui/src/local_ai_install.rs`** (new): the card, the Downloads group,
  Install a model… and its dialog, the token, the drive question, the Maya
  route.
- **`local_ai_page.rs`**: the card and Downloads above Models, Install a
  model… under Models, the empty line ("Or use Install a model… below."),
  `install_engine_pub`, `gpus_pub`; with AI off both groups hide.
- **`local_ai_director.rs`**: each refresh also reads `recommend` and the
  downloads; a download's progress event redraws only Downloads (the rest
  of the page isn't read every second).

## Step 0's answers

- **The Hub** (Dec 17): `GET /api/models/<repo>` → `sha`, `gated`
  (`false`/`"auto"`/`"manual"`); a gated repo's list is readable without a
  sign-in. `GET /api/models/<repo>/tree/<rev>?recursive=true` with LFS
  sizes. A missing or private repo answers **401** "Invalid username or
  password." (not 404). A gated file without access:
  `/<repo>/resolve/<rev>/<file>` → **401** `X-Error-Code: GatedRepo`, also
  with a token the Hub doesn't accept; a public file → 302 to the CDN. **A
  gated repo's LICENSE and README are public** (206): the access check asks
  about the row's largest file (found live, fixed, tested).
- **`hf`** in Gimbal's pinned nixpkgs (nixos-26.11 `58ac2f0`):
  huggingface-hub **2.4.0** (`hf`), hf-xet **1.8.0**. `hf download REPO FILE
  --revision REV --local-dir DIR` writes `DIR/.cache/huggingface/download/
  <hash>.incomplete`, then moves the file into place; Xet writes nothing
  for its first ~2 s. **Neither Xet nor plain HTTP continues a half
  file**: a stopped file starts over under a new `.incomplete` name and
  the old one stays behind. So Pause keeps finished files and restarts the
  one in progress, and leftovers are deleted at the end. `HF_TOKEN` in the
  environment works; `hf` prints update and "skill" hints (turned off with
  `HF_HUB_DISABLE_UPDATE_## The checks

- `scripts/check.sh` passes (Dec 17): fmt, clippy `-D warnings`, **1,267
  tests** on a private headless Mango (`headless.sh: private headless
  Mango`), the release build, `cargo deny check`. `pgrep -x
  gtk4-broadwayd` empty afterwards.`).
- **The picks** (all Apache-2.0, none gated):
  - Gemma 4 E2B / E4B / 12B / 26B-A4B: Google's own QAT 4-bit GGUFs,
    `google/gemma-4-*-it-qat-q4_0-gguf` (E2B 3.35 GB, E4B 5.15 GB, 12B
    6.98 GB, 26B-A4B 14.44 GB), text only (the picture reader isn't
    fetched for a pick).
  - Qwen4 35B-A3B: Qwen publishes no GGUF. **Its GGUFs are much bigger than
    the scope assumed**: the model has 56.8 B weights in all (the base repo's
    safetensors count), so 4-bit is **33–36 GB** (ggml-org Q4_K_M 32.9 GB,
    unsloth UD-Q4_K_M 35.2 GB, lmstudio 36.1 GB), 3-bit (unsloth UD-Q3_K_XL)
    30.9 GB, 6-bit 51 GB; the scope's "about 20 GB" doesn't hold. unsloth's
    second part (11.5 GB in every low quant) is Qwen4's n-gram table, which
    Maya streams from the SSD.
  - **What that does to the table:** tier 2a (no card, 32–47 GB) can't run
    a 31 GB Qwen4 3-bit beside an 8 GB desktop, and 2b (48 GB+) only just
    fits the 4-bit. Built with a proposal for Kyle (see "Kyle decides"):
    2a = **Gemma 4 26B-A4B 4-bit** (14.4 GB; 4 B weights work on each word,
    so it suits a processor), 2b = **Qwen4 35B-A3B Q4_K_M from ggml-org**
    (llama.cpp's own publisher, 32.9 GB). The Maya tiers (4a–5b) are
    unaffected: Maya picks its own version (its FITQ pack or a GGUF that
    fits), so the card doesn't name a size there.
- **Maya without a terminal:** Maya's `maya.py` takes `--setup --model
  qwen4 [--qwen4moe-quant Q] --models-dir DIR --yes --no-start` (with
  `--yes` and no quant, it takes the one it recommends for this computer:
  the FITQ pack wherever it fits, else the largest GGUF that fits the
  cards). **`gimbal-maya setup` accepts only `--models` and `--here`** and
  runs Maya's setup interactively in a terminal. So the card's Install for a
  Maya tier opens that setup, with "In Maya's setup, choose Qwen4-35B-A3B
  and the version it suggests for this computer." **gimbal-nix change for
  later:** `gimbal-maya setup` passing `--model`, `--qwen4moe-quant` and
  `--yes` through (and running without a terminal when asked), so the card
  can install Maya's model with no questions.
- **Reading the computer:** this desktop reads 126,189 MiB RAM (123 GB),
  two 20 GB cards (the display card is 03:00.0), AMD Ryzen 9 9900X, 24
  threads, AVX2 → **tier 5b**. Every tier's row is checked with faked
  computers in `recommend.rs`'s tests.

## What differs from the brief

- **The reserves aren't subtracted before the tier lines.** The brief said
  usable VRAM = cards less 1.5 GB on the display card, then the lines. That
  would put every single 8 GB card (always the display card) on E4B, but
  the scope's notes give 8 GB cards the 12B ("at 4-bit it nearly fills an
  8 GB card"). The lines are the computer's own sizes, rounded; the reserves
  are used for Install a model's fit words. Kyle's scope wins over my brief.
- **Tier 3 needs no RAM line**: the scope's own example (a 12 GB card with
  12 GB RAM gets tier 3's 12B) doesn't meet tier 3's "16 GB+ RAM".
- **No AVX2 drops processor tiers 1–2 to tier 0** (as the brief said); a
  computer with a graphics card isn't affected.
- **`hf` doesn't resume a file** (step 0), so Resume restarts the file in
  progress; the brief assumed it continued.
- **A failure retries once without Xet**, like a stall, before failing.
- **Strata isn't offered** for the Maya tiers (no Gimbal recipe, no models
  here), as the brief proposed.

## Kyle decides

- **Tiers 2a and 2b** (processor only, 32–47 GB and 48 GB+): Qwen4 4-bit is
  33–36 GB, not 20. Built with 2a = Gemma 4 26B-A4B (14.4 GB) and 2b = Qwen4
  35B-A3B Q4_K_M (32.9 GB). **Decided Dec 17: Kyle kept both picks** ("Keep
  these picks"); no change to `recommendations.json`.

## Live checks

On Kyle's desktop, Dec 17: the built `gimbal-ai serve --port 13355` with
scratch `XDG_CONFIG/STATE/DATA/CACHE/RUNTIME` and `HF_HOME` under
`/tmp/gimbal-ai7-live`, `GIMBAL_HF` = the step-0 `hf` (2.4.0 + hf-xet
1.8.0), and a stand-in `secret-tool` that finds nothing (Kyle's keyring
never read). No engine units were running at its start (its leftover
check stops only Gimbal's own llama.cpp/vLLM units), and llama.cpp isn't
installed here, so the calibration queued after the download couldn't
load anything; no model was loaded.

- **`gimbal-ai recommend`**: "Tier 5b: Qwen4 35B-A3B (the version Maya
  picks for this computer). Why: 123 GB of memory and two graphics cards
  with 40 GB together." (Kyle's real director lists Maya's
  `qwen4-35b-a3b-q4`, so on his own setup the card says Installed; the
  scratch director has no Maya settings, so it didn't.)
- **`hf.repo` on the real Hub:**
  - `https://huggingface.co/google/gemma-4-12B-it-qat-q4_0-gguf` → rev
    `29d0977734`, one row "Q4_0 7.2 GB, fits on your graphics card, with
    the picture reader".
  - `unsloth/Qwen4-35B-A3B-GGUF` → 23 rows (UD-IQ1_S 22 GB … BF16 113
    GB), split parts joined, MTP/dflash files left out.
  - `meta-llama/Llama-3.2-1B-Instruct` → gated, one safetensors row,
    blocked (no vLLM). **Found a bug**: `access` came back empty because
    the check asked about LICENSE.txt, which gated repos keep public (206).
    Fixed (the row's largest file), with a test; checked again below.
  - `Qwen/Qwen2.5-0.5B-Instruct` → safetensors, blocked (no vLLM).
  - `nobody-here-xyz/not-a-repo-123` → "There's no model called
    nobody-here-xyz/not-a-repo-123 on Hugging Face, or it's private."
- **A real download**: `Qwen/Qwen2.5-0.5B-Instruct-GGUF` Q4_K_M (491 MB,
  rev `9217f5db79`) into `/tmp/gimbal-ai7-live/Models`. Paused at 67 MB
  (`downloads.json` kept it, `hf` stopped), resumed (the file started over,
  ~34 MB/s), done 17 s after starting: the file in
  `Models/Qwen2.5-0.5B-Instruct-GGUF/`, the 67 MB leftover `.incomplete`
  deleted, the scan found `qwen2.5-0.5b-instruct-q4`, `downloads.json`
  removed, log lines `download-started` and `download-done`.
- **Broadway** (private `gtk4-broadwayd :7`, private session bus, the
  scratch director): the card (shot 1). The dialog showed two bugs, both
  fixed: it didn't grow when the rows came, so they were cut off (now a
  fixed 600×620 with a scrolled body), and it chose the 1-bit row first
  ("the smallest that fits"); it now chooses the best that runs well
  (`best_row`, tested). Shots after the fix below.

- **After the fixes**: the gated Meta repo now answers `access:
  needs_token`. The dialog keeps its height, the Qwen4 repo's 23 rows show
  in a scrolled list, and the 1-bit row isn't chosen (shot 2).
- **Broadway's limits** (as in the skill's notes): `gtk4-broadwayd` aborted
  three times (`broadway-output.c:458 … reused_node->consumed`) while the
  dialog opened or redrew, taking the app with it; typing reaches the app
  only as key presses; scrolling moves about a row a step. So the chosen
  row, the token field, the drive question and Downloads weren't seen
  there; the UI tests cover them. They're on the hand-test list.
- **Shots** (`docs/notes/ai6-ai7-shots/`): `1-card-tier-5b.jpg` (the card on
  this desktop), `2-install-a-model-rows.jpg` (Qwen4's rows after the fix).
- **Afterwards:** the scratch director, the app, `gtk4-broadwayd` and the
  private bus stopped by PID; `/tmp/gimbal-ai7-live` deleted (with the
  491 MB test model); nothing left on 13355, 8087 or 13310–13399; no
  `gimbal-ai-*` engine units were running before or after.

## Tests

- **gimbal-ai `recommend.rs`** (9): the shipped table (every llama.cpp pick
  has a 40-character revision, `.gguf` files over 1 GB; Maya picks name a
  model), each row of the scope's table, round-down at the lines, cards
  adding / under 6 GB / short RAM, no AVX2, battery, the old table, the why
  line (a/an), `/proc/cpuinfo`, a scratch `/proc` + sysfs computer, days and
  fit words.
- **gimbal-ai `hf.rs`** (4): links and names, split rows and helpers,
  Google's names and a safetensors repo, `Link` pages and folder names.
- **The director `download_tests.rs`** (10, a stand-in `hf` script and a
  fake Hub on 127.0.0.1): a download to the end with the real scanner
  finding a real GGUF (folder joined, starting context 8192 set, no
  leftovers, `--revision`, `HF_XET_HIGH_PERFORMANCE=1`); the token only in
  `hf`'s environment, never its arguments or the log; Pause, a new director
  listing it Paused, Resume to the end; a stall retried without Xet; a 401
  failure in words after one retry; Cancel deleting only the job's files;
  no room, `../` paths, a taken folder; a gated repo (licence public, model
  file 401) → `needs_token`, a bad token → `token_rejected`, a missing repo,
  a bad link; a second tree page followed, rows joined with their fit;
  `recommend` on a scratch 32 GB computer → 2a.
- **gm-ui** (2 unit tests in `local_ai_install.rs`: the first choice,
  progress words; 4 UI tests on a private display): the card by tier (12B,
  tier 0 with battery and old-table notes, a Maya tier, Installed with Set
  as default, Hide and Show again); the card's Install → drive question →
  `models.download` with the pick's repo, revision and context; Install a
  model… (a bad link, rows with size and fit, the best chosen, the
  download, a gated repo's token saved and the repo read again, a blocked
  safetensors row, the Hub not answering); Downloads (words, Pause, Resume,
  Try again, Cancel's question first).
- `a_failed_save_says_so` (Default apps, untouched since 0.23.0) failed in
  two full runs (and once at 0.39.1, recorded then as a flake) and passed
  alone: it checked the failure line after a single `spin()`, while the save
  runs off the main thread. It now waits for the line (`settle`). Likewise
  `connect_lists_a_servers_models` (AI8e) read the saved pick after one
  `spin()` and failed once; it now waits for the save. These two test
  waits are the only changes outside AI6 + AI7.

## The checks

- `scripts/check.sh` passes (Dec 17): fmt, clippy `-D warnings`, **1,267
  tests** on a private headless Mango (`headless.sh: private headless
  Mango`), the release build, `cargo deny check`. `pgrep -x
  gtk4-broadwayd` empty afterwards.

## Still to check by hand

- The card's Install for a Maya tier on a computer without Maya (Store →
  recipe → Maya's setup in a terminal), and with Maya.
- A real gated repo with a real read token (Kyle's to paste).
- Each pick on matching hardware (the scope asks every pick to be run once):
  only tier 5b matches this desktop; the laptop is another tier.
- The dialog's chosen row, the token field, the drive question and the
  Downloads group on a real screen (Broadway crashed or scrolled a row at a
  time; the UI tests cover their behaviour).
- After `gimbal update`: `systemctl --user restart gimbal-ai`, as after
  the last releases, so the director has `hf` and the new methods.

## Released

Dec 17 as **0.65.0** (Kyle: "Release AI6 + AI7"). Tag `v0.65.0` at
`c683f4c`; `scripts/check.sh` passed on it (1,267 tests). gimbal-nix
main=stable=`dbeed79` (input bump, CHANGELOG 0.65.0). Kyle's system built
without switching: `gimbal-manager-0.65.0`, and the `gimbal-ai` user unit
has `GIMBAL_HF` = hf 2.4.0. Package cache gimbal-cache `2de34a2` (14 paths,
verified). After `gimbal update`: `systemctl --user restart gimbal-ai`.
