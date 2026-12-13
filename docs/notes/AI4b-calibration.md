# AI4b: Find the largest context size that fits, and Ollama's context size

Brief: `gimbal-manager-prompts/AI4b-calibration.md` (Kyle: brief attached
with `/gimbal-os`, Dec 13). Built Dec 13 on top of 0.52.0 (`80d688e`).
Gimbal Manager only; commit locally, Kyle pushes. The version is the next
free one at release (0.53.0).

**Released Dec 13, 2026 as 0.53.0** (Kyle: "Just go ahead and release
it", after he chose not to run Maya live first): tag `v0.53.0` at `4181dd7`
("Release 0.53.0" on `4306e1f`, AI4b). check.sh on the release commit: all
checks passed, 971 tests. gimbal-nix main=stable=`584f487` (input bump,
CHANGELOG 0.53.0 and "Gimbal OS bf35cb6." under 0.52.0); Kyle's system
built with `gimbal-manager-0.53.0` and the `gimbal-ai` unit; cache
gimbal-cache `55ba966` (14 paths, verified). Maya is still not run live.

The contract is `docs/director.md` (new: "Calibration (AI4b)", the
`calibrate`, `calibrate.cancel` and `calibration` methods, the events, the
result's shape, and Ollama's context size).

## What was built

**gimbal-ai (the director)**

- `calibration.rs` (plain data, no tokio): Quick's sizes (the presets up
  to the trained maximum, up until one doesn't load, down while nothing
  fits, then one halfway step per answer, at most 12 loads; sizes within
  1,024 tokens are the same size), llama.cpp's `-lv 4` lines per device,
  Ollama's `/api/ps` outcome, Maya's estimate from `/api/context`, the
  filler generator (plain sentences, a number stated once near the start,
  the question at the end), the fill's answers and speeds (llama.cpp's
  `timings`, Ollama's durations), a fill request that can be stopped (the
  connection closes, so the engine stops), the time estimates, and
  `calibration.json` (schema 1) with "old" (engine version, cards, total
  RAM, reserve, model file).
- `director/calibrate.rs`: calibration as the queue's lowest entry. Starts
  only with the queue empty, nothing answering, a quiet minute since the
  last request began or ended (`Config::quiet`, a test clock), and not on
  battery. Unloads what's loaded first (a swap). Any request (and an Ollama
  size change) makes it give way at once: the test load's unit is stopped
  or the fill's connection closed, the test model unloads, the step is
  redone after the next quiet minute. The screens' card and RAM are read
  every second (`Config::calib_poll`) while a load or fill runs. After
  every unload it waits for the cards' memory to come back (below). One
  model at a time, others in order. AI off / SIGTERM: stops, nothing
  loaded. Maya's own size is loaded back after Thorough changed it.
- The adapters: `calibration()` (llama.cpp: loads with placement and a
  probe; Ollama: loads with placement; LM Studio: loads, placement unknown;
  Maya: estimate; Strata, vLLM: not offered), `test_load`, `abort_load`,
  `tokenize_url` (llama.cpp, Maya), `fill_shape`, `numbers` (Maya), and
  **`set_context`** (Ollama only, T6; the trait's default says the engine
  takes the size at load).
- **T6, Ollama's context size:** `context_fixed()` is gone for Ollama; the
  size is the model's own `num_ctx`, set in place with `/api/create` and
  checked with `/api/show`; `ollama_own_ctx` (missing / `null` / a number)
  records the value replaced, once; `settings.set` with `"context": null`
  puts it back; a change waits for the model's answers (a `Context` job in
  the swap queue); Ollama not running → an `error` event with "Ollama isn't
  running; the size is set when it is." and it's set when Ollama answers.
- The socket: `calibrate {name, mode, at_all, apply}` → `{id, name, mode}`
  at once (a second request for the model replaces the first);
  `calibrate.cancel`; `calibration` (the result, old or not, not offered,
  the dialog's times, running, waiting, on battery); `status.calibration`
  and `calibration_waiting`; events `calibrating`, `calibrated`,
  `calibration_failed`, `context`. `models` rows have `calibration_off`.
- `gimbal-ai calibrate NAME [--thorough] [--at-all] [--stop]` (follows the
  run) and `gimbal-ai calibration NAME [--json]`; `status` has a line for
  it.
- Log kinds `calibrate-queued|start|pause|done|stopped|failed|put-back`,
  `calibrate` per step (size or length, outcome, seconds, every card's free
  MiB, RAM free; Thorough's prompt tokens, answered, found, speeds), and
  `context`. Never the fill's text.

**Gimbal Manager (Local AI)**

- `local_ai_calib.rs`: in the opened row under Context size, "Largest size
  that fits" with **Find the largest size that fits…**; the dialog (what it
  does, Quick: about N minutes, Thorough: about N minutes or more, the size
  Thorough fills once Quick has two, Start/Cancel, "Plug in to calibrate."
  with Start off on battery); while it runs, the row's subtitle and the
  status group's line ("Calibrating… 64K fits, trying 128K · about 2
  minutes left", "Calibrating… paused while you use it", "Waiting to
  calibrate"), the sizes so far and **Stop**; the result ("Fits on the
  graphics cards: **459K** (full speed). Fits at all: **1010K** (part of
  the model in RAM). Measured December 13."), Thorough's table, **Use this
  size** (a drop-down with the on-the-cards size first) and **Run again**;
  an old result greyed with why and Use this size off; Strata's and vLLM's
  rows say "Strata manages its own memory." / "vLLM sizes its own memory."
- Ollama's Context size is a normal control again: "Ollama's own default."
  when the model has none, "Sets this model's size in Ollama, for every app
  that uses it.", and **Use Ollama's own size** once Gimbal has changed it.
- Search: "calibrate", "calibration", "largest context" → Local AI (AI on
  only).
- Every widget is `agent-local-calib-…` (or `agent-local-ollama-own`); none
  is built with AI off.

## Decisions taken differently from the brief (for Kyle's review)

1. **llama.cpp's "on the cards" answer uses `--fit on`, not `--fit off`.**
   Step 0 showed that with `-c` given, `--fit on` never lowers the context:
   it moves layers to RAM instead and says "offloaded N/M layers to GPU". So
   one load at each size with `--fit on --fit-target LIST` gives both
   answers (N = M: on the cards; less: part in RAM; failed: too big), with
   llama.cpp itself keeping the screens' reserve, where `--fit off` would
   fill the screens' card until the one-second check caught it. Half the
   loads, and the screens are never squeezed. The one-second check still
   runs.
2. **The probe** (brief T2, "if T0.1 found…"): with **no `-c` at all**
   (not `-c 0`, which counts as "the full context requested" and isn't
   lowered), `--fit` lowers the context to what fits with every layer on
   the cards and says so. That probe load is the first on-the-cards answer
   and the guess; no second verify load (it is that load).
3. **Ollama "none" is `"num_ctx": null`.** `parameters: {}` keeps the
   inherited value, `0` breaks the model (it loaded at 4 tokens); `null` is
   stored as `num_ctx <nil>`, which Ollama loads at its default (4096 in
   0.40) and `/api/show` shows as `<nil>`. A modelfile exported with `ollama
   show --modelfile` would carry that `<nil>` line.
4. **Maya's Quick doesn't use `measured.json`:** it holds what a load used,
   not the cache's cost per token, so Quick always does its one load.
5. **LM Studio** gives only "at all" (its docs don't say whether `lms ps
   --json` shows where layers went); the result says so in the row.
6. **Setting an Ollama model's size makes calibration give way** like a
   request (otherwise the change would wait for a whole Thorough run).
7. **Ollama 0.40's `manifests-v2`** (found live, an AI2 gap): Gimbal only
   read `manifests/registry.ollama.ai/…`, so with current Ollama it couldn't
   find a model's GGUF: no memory estimate (which T6's memory check needs)
   and no blob list for Remove. Both layouts are read now (`ollama.com` is
   the same registry); test added.

## Step 0 (Dec 13)

1. **llama.cpp** (`nix-shell -p llama-cpp-rocm`: llama-cpp 1.0.0, build
   12359, commit b1b770d):
   - The memory lines need `-lv 4` (at the default 3 there are none):
     `llama_prepare_model_devices: using device ROCm0 (AMD Radeon RX 7900
     XT) (0000:03:00.0) - 20378 MiB free`, `load_tensors: offloaded 29/29
     layers to GPU`, `load_tensors: ROCm0 model buffer size = 642.45 MiB`
     (and `CPU_Mapped`), `llama_kv_cache: ROCm0 KV buffer size = 9865.00
     MiB` (and `CPU`), `sched_reserve: ROCm0 compute buffer size = 3001.50
     MiB` (and `ROCm_Host`), `llama_context: n_ctx = 524288`, and at exit a
     `memory breakdown [MiB]` table per device (total, free, self, model,
     context, compute, unaccounted ~220–260 MiB). No prompt text at `-lv
     4` (checked in the journal after Thorough).
   - What `--fit` prints: "projected to use 67715 MiB of device memory vs.
     40526 MiB of free device memory", per-device targets, "context size
     reduced from 1010000 to 475392 -> need 33418 MiB less memory in
     total" (only with no `-c`), `set ngl_per_device[1].n_layer=9`,
     "successfully fit params to free device memory".
   - With **`-c 0`**: "user has requested full context size of 1010000 ->
     no change" and layers moved instead (14/29 on the cards, 29.6 GB of
     KV in RAM). With **no `-c`**: lowered to 475,392 with 29/29 on the
     cards. 256K: 29/29; 512K: 27/29.
   - `--fit off` too big (512K on the second card alone): exit 1 after "allocating
     28672.00 MiB on device 1: cudaMalloc failed: out of memory", "failed
     to allocate buffer for kv cache".
   - Test models: Qwen2.5 0.5B Instruct Q4_K_M (491 MB, 32K) and **Qwen2.5
     7B Instruct 1M Q4_K_M** (bartowski, 4.68 GB, trained 1,010,000), in
     `/tmp/gimbal-ai4b-models`, deleted afterwards.
2. **Maya** (read only, v1.2.11): `serve/server.py` `_context_cost` reads
   the engine's start lines (`state/KV (N ctx) G` per GPU) into `kv_gb` at
   `kv_ctx`; the dashboard scales it linearly. `maya.py`'s formulas are
   linear per token: `qwen_kv_gb = ctx × QWEN_KV_BYTES`, `mm3_kv_gb` (a
   streamed cache's RAM) linear, its VRAM a ring plus linear index bytes
   (so linear scaling errs high, the safe side). `/api/context` also has
   `tested` (`CONTEXT_TESTED`, 262,144 by default) and `trained`. Kyle's
   `~/.local/state/gimbal-ai/measured.json` doesn't exist (the unit hasn't
   run as Kyle). No Maya run.
3. **LM Studio** (docs only, not installed): nothing says whether `lms load
   --context-length N` refuses or spills, or whether `lms ps --json` shows
   placement. So: a load that fails is too big; one that loads only "fits".
4. **Tokenizers:** llama.cpp `POST /tokenize {"content"}` → `{"tokens"}`
   and `/detokenize`; Maya answers the same `/tokenize` and `/detokenize`
   (and `/api/tokens` for its meter); Ollama has none (a short request's
   `prompt_eval_count` gives characters a token); LM Studio: a short
   request's `usage.prompt_tokens`. llama.cpp's and Maya's chat answers
   both carry llama.cpp's `timings` (`prompt_per_second`,
   `predicted_per_second`).
5. **Ollama** (scratch `ollama serve` from `nix-shell -p ollama`, 0.40.17,
   `OLLAMA_MODELS=/tmp/gimbal-ai4b-ollama/models`, the 0.5B GGUF as
   `tiny`):
   - **A model's own `num_ctx` holds through `/v1`:** set to 8192, then
     `/v1/chat/completions` → `/api/ps` `context_length: 8192`. So T6 was
     built.
   - In place: `POST /api/create {"model": "tiny", "from": "tiny",
     "parameters": {"num_ctx": 8192}}` works; `/api/show` before and after
     (template, system, license, details, model_info…) differs only in
     `parameters` and the modelfile's `PARAMETER num_ctx` line.
   - Removing: `parameters: {}` keeps 16384 (inherited); `null` →
     `num_ctx <nil>`, loads at 4096; `0` → loads at 4 tokens (broken).
   - Changed while loaded (8192 → 16384): the next `/v1` request loaded it
     at 16384.
   - `/api/generate {"keep_alive": -1, "options": {"num_ctx": 4096}}`:
     `/api/ps` 4096, the model's own still 16384: Quick's temporary loads
     work.
   - nixpkgs' `ollama` is CPU-only here: `size_vram` is 0, so live
     everything is "part in RAM"; the on-the-cards case is tested with
     recorded `/api/ps` answers.

## The live run (Dec 13, Kyle's desktop)

The director ran by hand from the release build, scratch
`XDG_CONFIG_HOME`/`STATE`/`DATA`/`CACHE` under `/tmp/gimbal-ai4b-live`, AI on
in a scratch `agents.json`, `/tmp/gimbal-ai4b-models` its only folder,
`llama-server` from `nix-shell -p llama-cpp-rocm` on its PATH, port 13300,
`XDG_RUNTIME_DIR` Kyle's (as in AI4's run). Never as Kyle's unit. Both
cards idle before (1.3–1.7 GB in use on the screens' card by the desktop).

**Quick, Qwen2.5 7B 1M** (AI4's estimate before: "About 64 GB at this
size; up to 986K fits (estimate)", which counts RAM and VRAM together):

| Try | Outcome | Time | 11:00.0 | 03:00.0 (screens) | RAM |
| --- | --- | --- | --- | --- | --- |
| probe → 459K–468K | on the cards (29/29) | 4 s | +19 GB, 1.2 GB free | +12 GB, **6.1–6.2 GB free** | — |
| 512K | part in RAM (27/29) | 4 s | +18 GB, 1.6 GB free | +14 GB, 4.0–4.1 GB free | ~2 GB |
| 1010K (1,010,176) | part in RAM | 11 s | +18 GB, 1.7 GB free | +13–14 GB, 4.8–4.9 GB free | ~30 GB |
| halfway 484–485K | part in RAM | 3–4 s | +19 GB | +14 GB, 4.4–4.9 GB free | — |

- **Fits on the graphics cards: 459K–468K; fits at all: 1010K** (the
  trained maximum). Four loads, 22–31 s each run (three runs; the probe's
  size moves a little with what the desktop uses).
- The screens' card never went under the 3.5 GB reserve (lowest 3.7 GB, at
  512K in the third run). One probe left 56 MB free on the **other** card
  (11:00.0): that's llama.cpp's own 1 GiB margin there, and its fit isn't
  exact; the reserve rule is for the screens' card.
- Qwen2.5 0.5B (32K): one load, the probe, all on the cards, 2 s. Its note:
  "The engine's own count (1.1 GB) and the cards' (1.7 GB) differ by 35%"
  (llama.cpp's ~220 MiB a device it doesn't count).
- **Use this size** (459K, from the row): `settings.json` got `"context":
  470016` through the director; `gimbal-ai models` then said 459K. Nothing
  else ever wrote `settings.json`.

**A real request in the middle of Quick** (`curl` to the 0.5B through
13300, twice):

- 14:45:54 sent → 14:45:56 `calibrate-pause` (the 512K test load stopped)
  → 14:45:57 the 0.5B loaded (1.0 s) → answered, `waited_ms=2832`,
  `total_ms=2967` (200). 14:46:57 `calibrate-start` (a quiet minute after
  the answer ended), the 0.5B unloaded as a swap, the 512K step redone.
- 15:23:40 sent → answered in 2.84 s → resumed 15:24:43.

**Thorough at 459K (470,016), the 7B** (Quick's result reused; while
`check.sh` and UI builds also ran on the processor):

| Length | Prompt tokens | Reading | Writing | Answered | Time |
| --- | --- | --- | --- | --- | --- |
| 118K (117,504) | 117,358 | 1,162 tokens/s | 32.3 tokens/s | yes, found the number | 102 s |
| 235K (235,008) | 234,460 | 624 tokens/s | 19.3 tokens/s | yes, found | 378 s |
| 458K (468,992) | 468,275 | 324 tokens/s | 10.9 tokens/s | yes, found | 1,447 s |

Thorough took **32 minutes** (1,932 s).

**Ollama live** (a scratch `ollama serve` on 127.0.0.1:11434, nothing else
there; `tiny` imported fresh, no `num_ctx`): the director and Gimbal
Manager ran with `ollama` on their PATH.

- The row: "Ollama's own default. About 568 MB at this size; up to 32K
  fits (estimate). Sets this model's size in Ollama, for every app that
  uses it." Presets → 8K: `/api/show` `num_ctx 8192`; `settings.json`
  `"ollama_own_ctx": null`; `/v1` through the director **and** Ollama's own
  `/v1` both loaded it at 8192 (`/api/ps`).
- **Use Ollama's own size**: `num_ctx <nil>`, the settings entry gone, the
  next `/v1` load at 4096.
- Quick on it: 8K, 16K, 32K loaded with `options.num_ctx` (part in RAM:
  the CPU build), "Largest size that fits: 32K"; afterwards the model's own
  size still `<nil>`, nothing loaded, no `/api/create` from Quick in
  Ollama's log.

**Found and fixed during the run:**

- After a test unload, the next load came before the cards had their VRAM
  back, so `--fit` saw them full and put **everything** in RAM (512K showed
  +0 MB on both cards). The director now waits for the memory to come back
  (to within 512 MiB of before, or two steady readings, up to 20 s).
- The probe chose 469,760 (not a multiple of 1,024), and the planner took
  it for a halfway step and skipped the real one; llama.cpp also rounds
  1,010,000 to 1,010,176. Sizes within 1,024 tokens now count as one.
- The dialog's times were far off (Quick "130 s" for 25 s, Thorough "64
  minutes" for 32): it now uses the last run's own times when there are
  any, about four loads for llama.cpp's probe, and the run says the time
  left as it goes ("about 2 minutes left").
- Gimbal Manager could draw an older status after a newer one (two reads
  finishing out of order); each refresh is numbered and an older one is
  dropped.
- Ollama 0.40's `manifests-v2` (above).

**Maya was not run live.** Loading Kyle's Qwen4 uses most of the RAM and
VRAM, so the brief leaves it to Kyle. Maya is tested against a fake Maya in
the director's tests (its estimate capped by `tested`, Thorough at 256K and
its own 128K loaded back afterwards, `calibrate-put-back` in the log) and
the estimate's arithmetic in `calibration.rs`.

Afterwards: every process stopped by its PID (director, `llama-server` units
gone with it, `ollama serve`, the private `gtk4-broadwayd`, D-Bus and the
app); nothing listening on 13300, 13310–13399, 11434, 11500 or 8087; no
`gimbal-ai-*` unit; `/tmp/gimbal-ai4b-*` and `/run/user/1000/gimbal-ai`
removed.

## Screenshots (`AI4b-calibration/`)

From the private Broadway display (`gtk4-broadwayd :7`), the app on its own
D-Bus with the run's scratch folders, against the live director:

- `dialog.jpg`: Find the largest size that fits, Quick "about a minute",
  Thorough "about 3 minutes or more" (the 0.5B).
- `running.jpg`: the 7B's row during Thorough: "Calibrating… filling 458K
  tokens (3 of 3). So far: 459K: on the cards, 512K: part in RAM, 1010K:
  part in RAM, 485K: part in RAM", with Stop; the status group's line.
- `waiting.jpg`: the 0.5B "Waiting to calibrate" behind it, and the status
  line "… · Waiting to calibrate: qwen2.5-0.5b-instruct-q4".
- `paused.jpg`: "Calibrating… paused while you use it" in the row and the
  status group, the 0.5B loaded for the request.
- `result.jpg`: the 7B's result, Use this size (on the cards first) and
  Thorough's table.
- `ollama.jpg`: the Ollama model at 8192 with Use Ollama's own size.

Broadway aborted once (`broadway-output.c:458`, its known bug) right after
**Use this size** was pressed; the setting had been saved.

## The check

`scripts/check.sh` (rust-gtk shell, rustup 1.95.0) on the final tree: fmt,
clippy `-D warnings`, the tests (`headless.sh: private headless Mango`; no
`gtk4-broadwayd` of its own left), the release build and `cargo deny
check`: **all checks passed, 971 tests, 0 failed** (gimbal-ai 110, gm-ui
254). An earlier full run had two UI failures: the known search-scroll
flake ("the row to reach the top"), which passed three runs in a row after,
and my own progress test, which held a row the refresh had replaced (and
showed the out-of-order refresh fixed above).

New tests: gimbal-ai's planner (doubling, the halfway steps, the guess, the
live run's rounding, going down, the 12-load cap, no placement), llama.cpp's
lines, the log/cards mismatch, Ollama's outcome, Maya's estimate, the
filler, the answers' speeds, the file and "old"; llama.cpp's test load
(the probe's exact command, the newest start in the journal, too big),
Ollama's temporary loads and `set_context` (in place, checked, `null`, not
running) and `manifests-v2`, LM Studio's test load, not offered for Strata
and vLLM; the director against the extended fake engine (a scratch screens'
card that fills as it loads, a size it can't load, a fill length that
crashes, right or wrong answers, a fake Ollama and a fake Maya): Quick's
two answers with `settings.json` unchanged and old once the reserve
changes, the reserve stopping a load, a request mid-load served first and
the step redone after a quiet minute on the test clock, Thorough's three
lengths and a request mid-fill closing it, a crash with one halfway retry,
battery, AI off mid-load, cancel, one model at a time, Ollama's size (set,
recorded once, a number or none, put back, changed outside, not running,
waiting for an answer), Maya's estimate and its own size put back. Gimbal
Manager: the dialog and its times, battery, the running/paused/waiting
lines and time left, Stop, the result with two sizes and the table, Use
this size, an old result, not offered, Ollama's row, the search words.

## What Kyle checks after release

1. AI → Local AI → open a GGUF model → **Find the largest size that fits…**
   → Quick. It waits for a quiet minute, then the row says "Calibrating…";
   using a local model meanwhile pauses it ("paused while you use it") and
   it carries on a minute later.
2. The result's two sizes, and that **Use this size** changes Context size
   (and nothing changes before).
3. With Ollama installed: an Ollama model's Context size sets its
   `num_ctx` (`ollama show MODEL --parameters`), and Use Ollama's own size
   puts it back.
4. Maya (his call): "May I run a Quick calibration on Maya's Qwen4 through
   the director?" One load at its size and an estimate from its own
   numbers; compare with Maya's dashboard.

## Not done here

- Maya live (Kyle's yes needed), LM Studio and vLLM (fixtures only), an
  Ollama build with a graphics card (on-the-cards from recorded answers),
  Thorough at the "at all" size, and a request in the middle of a live fill
  (tested against the fake engine; live, the pause was during Quick).
