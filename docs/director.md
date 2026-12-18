# The director: `gimbal-ai`

Gimbal's local AI director gives every local model on the computer **one
address**, loads the right model on the right engine when a client asks for
it, keeps **one big model loaded at a time**, and never stops an answer in
progress. It is a standalone program with no GTK (crate `crates/gimbal-ai`,
binary `gimbal-ai`); Gimbal Manager is one of its clients. This document is
its contract: keep it current with the code.

Plan: `gimbal-manager-prompts/SCOPE-AI.md` (AI-D3, AI-D4, AI-D11, AI-D13,
AI-D14, AI-D15). Built in AI4 (`AI4-the-director.md`); calibration and
Ollama's context size in AI4b (`AI4b-calibration.md`).

## Running it

| | |
| --- | --- |
| Program | `gimbal-ai serve` |
| Chat address | `http://127.0.0.1:13300/v1` (OpenAI-compatible, streaming) |
| Control socket | `$XDG_RUNTIME_DIR/gimbal-ai/control.sock` (folder `0700`, socket `0600`) |
| Tailnet door | `http://127.0.0.1:13304` (loopback only; only while **Use from my other devices** is on) |
| Speech (AI9) | `POST /v1/audio/transcriptions`, `POST /v1/audio/speech` on the chat address (below) |
| User unit | `gimbal-ai.service`, `WantedBy=default.target`, `ConditionPathExists=%h/.config/gimbal-ai/run` |
| Settings | `~/.config/gimbal-ai/settings.json` (schema 2) |
| Stable names | `~/.local/state/gimbal-ai/names.json` |
| What loads used | `~/.local/state/gimbal-ai/measured.json` |
| Calibration's results | `~/.local/state/gimbal-ai/calibration.json` (AI4b) |
| Log | `~/.local/state/gimbal-ai/log` (5 MB, one old file `log.1`) |
| The AI switch | `~/.config/gimbal/agents.json` (`enabled`) |

- It never needs root.
- **AI off** (`enabled` false or missing): `serve` exits at once with a log
  line. If AI is turned off while it runs, it notices within 3 seconds,
  unloads what it loaded, and exits.
- **Port 13300 taken:** it exits with an error naming the port. It never
  picks another port.
- **Port 13304 taken** while the tailnet door turns on: the door reports
  "Port 13304 on this computer is in use by another program, so other
  devices can't be let in." and doesn't open; a start with `on` retries it.
- **Stopping** (SIGTERM, as `systemctl --user stop` sends): no new requests
  (503), the answers in progress finish (at most 120 s), then what it loaded
  unloads (Project Maya only once it's idle), and it exits. The unit's
  `TimeoutStopSec=150` covers this.
- Gimbal Manager creates the marker `~/.config/gimbal-ai/run` and starts the
  unit when AI is on and Local AI has at least one model; it removes the
  marker and stops the unit when AI goes off or the last model goes.
- Engines it starts (llama.cpp, vLLM) are transient user units,
  `gimbal-ai-<engine>-<name>.service` (`systemd-run --user --collect`). When
  the director runs as `gimbal-ai.service` they are bound to it
  (`BindsTo=`, `After=`), so stopping it stops them; a director started by
  hand stops them itself, and stops leftovers from a crash when it starts.
  Each has its own journal: `journalctl --user -u gimbal-ai-llama-cpp-NAME`.

### Bundling it elsewhere (Mercury)

`gimbal-ai serve` needs only: the engines on `PATH` (`llama-server`,
`vllm`, `ollama`, `lms`, `gimbal-maya`; for speech `whisper-server`,
`sherpa-onnx-offline-tts`, and ffmpeg through `GIMBAL_FFMPEG`), `systemd-run`/`systemctl --user`
for engines it starts, and the files above. Another program talks to it as
Gimbal Manager does: the chat address for chat, the socket for everything
else. `gimbal-ai serve --port N` serves on another port (tests, live checks).

## Models and names

Every model found (AI2's finder: models folders, the engines' stores, the
Hugging Face cache, on every drive) gets a **stable name** that never
changes between scans: its name in lowercase with dashes (dots kept), plus
`-qN` for its bits, plus `-2`, `-3` … when two clash. Example:
`qwen4-35b-a3b-q4`. Names are kept by the model's `key`.

The engines' own names are **aliases**: Ollama's `llama3:8b` (with or
without `:latest`), Maya's config name (`maya-qwen4-fitq-4.0bpw`, with or
without `maya-`) and its `model_name` (`qwen4-35b-a3b`). Case is ignored.

Which engine runs a model: the engine it's registered with (Maya, Ollama,
Strata), else the first installed engine that opens it (LM Studio for its
store, llama.cpp for a GGUF, vLLM for a safetensors folder).

### Context size

A model loads at: the size the person set (`settings.json`), else the
engine's set size (Maya's config), else its trained maximum capped at what
the memory estimate says fits (AI-D14), else 8K. Strata's size is its own.

**Ollama's size is the model's own `num_ctx`** (AI4b T6): Ollama's `/v1`
reloads a model at its own size whatever it was loaded with (AI4's step 0),
but a model's own `num_ctx` applies to every request, `/v1` included
(checked Dec 13, Ollama 0.40.17). So setting an Ollama model's size (Context
size, or **Use this size**) changes the model itself, keeping its name:
`POST /api/create {"model": NAME, "from": NAME, "parameters": {"num_ctx":
N}, "stream": false}`, which leaves everything else as it was (`/api/show`
differs only in `num_ctx`), checked with `/api/show` afterwards. Apps that
talk to Ollama directly get the same size. The size shown is always what
`/api/show` says now (a size changed with `ollama create` outside Gimbal
shows as it is); 0 means the model has none and Ollama uses its default.

- The first time Gimbal changes a model's size it records the value it
  replaced in the model's settings, `ollama_own_ctx` (a number, or `null`
  for "it had none"; missing = not recorded).
- **Use Ollama's own size** is `settings.set` with `"context": null` for
  an Ollama model: the recorded value goes back (`"num_ctx": null` clears
  it: Ollama then shows `num_ctx <nil>` and loads at its default), and the
  record is cleared.
- The change waits for the model's answers in progress, like a swap; the
  next request loads it at the new size.
- Ollama not running: an `error` event with "Ollama isn't running; the size
  is set when it is.", and it's set once Ollama answers (tried every 10 s).

## The chat endpoint

Only `Host: 127.0.0.1:13300` or `localhost:13300` is answered (403
otherwise: DNS rebinding). A request with an `Origin` header other than
`http://127.0.0.1:13300` or `http://localhost:13300` gets 403, "Requests
from web pages aren't allowed." No CORS headers are sent. A body over 64 MiB
gets 413.

### `GET /v1/models`

Every model that isn't offline and has an engine:

```json
{"object": "list", "data": [
  {"id": "qwen2.5-0.5b-instruct-q4", "object": "model", "created": 0,
   "owned_by": "llama-cpp", "context_length": 32768,
   "meta": {"n_ctx": 32768}, "loaded": true}
]}
```

`context_length` and `meta.n_ctx` are the size it loads at, so clients
(Hermes, OpenCode) get the right number without loading anything.

### `POST /v1/*`

Any `POST /v1/...` with a JSON body (`/v1/chat/completions`,
`/v1/completions`, `/v1/responses`, `/v1/messages`, `/v1/embeddings`, …) is
forwarded to the model's engine. The director reads only `model` and
`stream`; it swaps the model's name for the engine's own and passes
everything else **byte for byte**. It never logs message text. An engine
without a route answers its own 404, which is passed on.

**Which model:**

| `model` | |
| --- | --- |
| a stable name or an alias | that model |
| missing, `""` or `"default"` | the default model; with none set, the loaded one; with neither, 400 "Choose a default model in Gimbal Manager → AI → Local AI." |
| unknown | 404, naming up to 10 models |
| on a drive that isn't connected | 409, "NAME is on a drive that isn't connected: DRIVE." |
| no installed engine runs it | 409 |
| a Strata model Strata hasn't loaded | 409, "Load it in Strata first: Strata loads its own models." |

**Loaded:** forwarded at once, as it streams. Several requests to the same
model run at the same time (the engine handles them).

**Not loaded** (the swap queue, AI-D4): requests wait in arrival order. For
a model that isn't "beside others", the doors close on the big model loaded
now (new requests for it queue behind the swap), its answers in progress
finish (at most 120 s; past that, the waiting requests get 503 "The model in
use didn't finish its answer in time; try again."), it unloads, the memory
check runs, the new model loads, and everything queued for it goes out. Then
the next model in the queue.

- A **streaming** request (`"stream": true`) that has to wait gets `200`
  with `text/event-stream` at once, an SSE comment `: loading NAME` every
  10 s, then the engine's answer. A failure after the 200 is one event,
  `data: {"error": {...}}`, then the stream ends.
- A non-streaming request just waits.
- A client that hangs up while waiting leaves the queue; one that hangs up
  while the engine answers closes the engine's connection, so the engine
  stops generating (llama.cpp logs "cancel task"; Maya sets its cancel on a
  disconnect).
- A load takes as long as the engine needs, up to 20 minutes. An engine that
  dies while loading ends the wait at once with its journal's last lines.

### Ollama-style routes

- `GET /api/tags`: `{"models": [{"name", "model", "size", "details":
  {"quantization_level"}}]}`.
- `POST /api/show {"model": NAME}` (or `name`): `{"details":
  {"quantization_level"}, "model_info": {"general.architecture": ARCH,
  "ARCH.context_length": N}, "parameters": "num_ctx N"}`.

These describe models; chatting in Ollama's own dialect (`/api/chat`) isn't
translated.

### `GET /health`

`{"ok": true, "loaded": NAME or null}`.

### Errors

OpenAI's shape, in plain words, naming the engine and the reason:

```json
{"error": {"message": "llama.cpp couldn't load qwen2.5-1.5b-instruct-q4: llama.cpp stopped while loading. Its last lines: …",
           "type": "server_error", "code": "engine"}}
```

`type` is `invalid_request_error` below 500, else `server_error`. Codes:

| Code | Status | Meaning |
| --- | --- | --- |
| `no_default` | 400 | no model named and no default |
| `bad` | 400 | the body isn't a JSON object |
| `forbidden` | 403 | Host or Origin refused |
| `unknown`, `not_found` | 404 | no such model, no such route |
| `offline`, `no_engine`, `strata` | 409 | see above |
| `too_large` | 413 | over 64 MiB |
| `engine` | 502 | the engine couldn't load, or didn't answer |
| `busy`, `stopping` | 503 | the model in use didn't finish; the director is stopping |
| `memory` | 507 | it doesn't look like it fits (below) |

## The memory check (AI-D13)

Before every load:

- **Free:** RAM `MemAvailable`; each AMD card's `mem_info_vram_total` −
  `mem_info_vram_used`; NVIDIA through `nvidia-smi`. A card with under 4 GiB
  of its own counts as RAM only.
- **The reserve** (`reserve_mib`, 3.5 GB out of the box) stays free on the
  card that drives the screens (a DRM card with a connected connector).
- **Needed:** the engine's own number (Ollama's `/api/ps` size from the
  model's last load), else what its last load at this context used
  (measured: free memory before less after; this is Maya's, since Maya can't
  say what a config needs before it loads), else from the files: the GGUF's
  size, projector included, plus the key–value cache, `n_layer ×
  n_kv_heads × (key_length + value_length) × context × 2 bytes`, plus 10%
  (hybrid and sliding-window models need less: it errs high); a safetensors
  folder's size plus 20%. With no number at all (Maya's first load) the
  engine checks its own memory.
- **The check:** needed ≤ free RAM + free VRAM − the reserve + what the
  models it unloads used.

If it doesn't look like it fits, a client gets **507** with the sentence
("Needs about 34 GB; 28 GB is free (RAM 20 GB, graphics cards 8 GB),
keeping 3.5 GB for the screens.") and "Load it from Gimbal Manager → AI →
Local AI to load it anyway." It never hangs and never loads it anyway. The
socket's `load` returns code `memory` with the numbers, and `load` with
`"anyway": true` loads once with no check. **Always load this model**
(`always_load`) skips the check for that model, through the chat endpoint
too.

The director never stops other programs to make room. llama.cpp runs with
`--fit on --fit-target`: the reserve on the display card (in ROCm's device
order, from the KFD topology), 1024 MiB elsewhere, so a wrong estimate
moves layers to RAM instead of running out.

## The control socket

Line-delimited JSON, protocol version **1**.

```text
→ {"v": 1, "id": 1, "method": "status", "params": {}}
← {"id": 1, "ok": true, "result": {...}}
← {"id": 2, "ok": false, "error": "plain words", "code": "bad"}
```

A request with a `v` this director doesn't speak gets `{"ok": false,
"code": "version", "error": "This director speaks protocol version 1, not
7."}`. A failure may carry data in `result` (`memory`'s numbers).

### Methods

**`hello`** → `{"versions": [1], "program": "gimbal-ai", "version":
"0.52.0", "address": "http://127.0.0.1:13300/v1"}`

**`status`** →

```json
{"version": "0.52.0", "address": "http://127.0.0.1:13300/v1",
 "loaded": [{"name": "qwen2.5-1.5b-instruct-q4", "engine": "llama-cpp",
             "context": 32768, "since": 1797166138, "uses_mib": 3318,
             "outside": false, "answering": 0, "beside_others": false}],
 "loading": null,
 "load_step": null,
 "queue": [{"model": "qwen4-35b-a3b-q4", "count": 2}],
 "last_swap": {"from": "qwen2.5-0.5b-instruct-q4", "to": "qwen2.5-1.5b-instruct-q4", "seconds": 1.3},
 "engines": [{"engine": "llama-cpp", "name": "llama.cpp", "installed": true, "running": true, "version": "1.0.0"}],
 "memory": {"ram_free_mib": 118784, "reserve_mib": 3584,
            "cards": [{"name": "card1", "pci": "0000:03:00.0", "total_mib": 20464, "free_mib": 17408, "display": true}]},
 "settings": {"schema": 2, "...": "..."}}
```

`outside`: loaded outside the director (Maya started from its launcher,
Ollama's own loads); the director notices those within 5 s while anything is
loaded, and before every swap, and counts them.

**`models`** → a list:

`kind` (AI9): `chat`, `speech-to-text` or `read-aloud`. Speech models have
no engine, so they're never in `/v1/models` or `/api/tags`.

```json
[{"name": "qwen2.5-0.5b-instruct-q4", "key": "path:/models/qwen2.5-0.5b-instruct-q4_k_m.gguf",
  "title": "Qwen2.5 0.5B Instruct", "engine": "llama-cpp", "context": 32768,
  "trained_context": 32768, "fits_context": 32768, "need_mib": 1112,
  "context_fixed": null, "loaded": false, "offline": false, "default": false,
  "settings": {"always_load": false, "beside_others": false}, "aliases": [],
  "calibration_off": null}]
```

`calibration_off`: why calibration isn't offered for it ("Strata manages
its own memory", "vLLM sizes its own memory").

**`engines`** → the `engines` list of `status`.

**`load {"name": NAME, "anyway": false}`** → `{"name", "engine"}` once it's
loaded (it waits its turn in the queue). Fails with `memory` (and `result`:
`{"need_mib", "usable_mib", "sentence"}`) when it doesn't look like it fits.

**`unload {"name": NAME}`** (or no name: every model) → `{"unloaded": true}`
once its answers in progress finished and it's unloaded.

**`rescan`** → `{"models": N}`. The director also looks again every 10
minutes while idle, never while loading.

**`settings.get`** → the settings (below).

**`settings.set {...}`** → the settings as saved. Any of:

```json
{"default_model": "NAME" | null,
 "models": {"NAME": {"context": 65536 | null, "always_load": true, "beside_others": true}},
 "idle_unload_min": 0..1440 | null,
 "reserve_mib": 0..65536,
 "slow_when_busy": true}
```

Checked (unknown keys and models refused with `bad`), then written under
the settings file's lock.

**`events`** → `{"events": true}`, then the connection receives one line per
event until it closes:

| Event | Fields |
| --- | --- |
| `queue` | `queue`: `[{"model", "count"}]` |
| `loading` | `model`, `step`, `other` (AI8e: one event per step, below) |
| `loaded` | `model`, `engine`, `context`, `seconds` (or `outside: true`) |
| `unloaded` | `model` (`outside: true` when the engine dropped it) |
| `error` | `model`, `code`, `message` |
| `scan` | `models` |
| `settings` | |
| `context` | `model`, `context` (Ollama's own size was set; `null`: cleared) |
| `calibrating` | `name`, `mode`, `phase`, `step`, `of`, `size`, `paused`, `why`, `on_cards`, `at_all` |
| `calibrated` | `name`, `result` (finished, or stopped with `finished: false`) |
| `calibration_failed` | `name`, `reason` |
| `lagged` | `missed` (the reader fell behind) |

**A load's steps (AI8e F3).** While a load runs, `status` has `load_step`
(`{model, step, other}`, or null) and each change is a `loading` event with
the same fields: `queued` (waiting for `other`, the model in use, to
finish its answer), `memory` (the memory check), `unloading` (`other`
goes first; one event per model), `starting` (the engine starts the
model). A model the scan saw loaded by its engine stops counting as loaded
once it's unloaded (its `models` row's `loaded` follows loads and unloads,
own and outside ones).

`status` also has `calibration` (the `calibrating` event's fields, or null)
and `calibration_waiting` (models waiting to be calibrated, in order).

**`calibrate {"name": NAME, "mode": "quick" | "thorough", "at_all": false,
"apply": false}`** → `{"id": N, "name", "mode"}` at once; the work happens
in the gaps (below). A second request for the same model replaces the
first. `at_all`: Thorough fills the "at all" size instead of the "on the
cards" one. `apply`: set the context size from the result when it's done
(for AI7's installs; nothing passes it yet). Fails with `not_offered` for
Strata's and vLLM's models.

**`calibrate.cancel {"name"}`** → `{"stopped": true}` once nothing of it
runs; what was measured is kept, `finished: false`.

**`calibration {"name"}`** →

```json
{"name": "qwen2.5-7b-instruct-1m-q4", "result": {...} | null,
 "old": "Measured before llama.cpp was updated; run it again." | null,
 "not_offered": null, "estimated": false, "quick_s": 130.0, "thorough_s": 1266.6,
 "running": {...} | null, "waiting": false, "on_battery": false}
```

`quick_s`/`thorough_s`: about how long each takes (the model's last load
time × the steps; Thorough adds the prompt tokens at the slowest reading
speed seen, else 1,000 a second, and Quick when there's no Quick result to
build on).

### The command

`gimbal-ai status | models | load NAME [--anyway] | unload [NAME] | rescan |
calibrate NAME [--thorough] [--at-all] [--stop] | calibration NAME` talk to
the running director through the socket and print plain words, or JSON
with `--json`. `calibrate` follows the run's progress until it's done
(Ctrl+C leaves it running). Exit 3: Local AI isn't running.

## Calibration (AI4b)

The largest context size that fits **on this computer**, measured: AI-D14's
estimate errs high on purpose, and hybrid and sliding-window models need far
less than its formula says. Nothing changes until the person presses **Use
this size** (Gimbal Manager), which is a plain `settings.set` of the
context.

**In the gaps (AI-D4).** Calibration is the lowest-priority entry in the
queue, never a program of its own. A step starts only while the queue is
empty, nothing is answering, no request came in or ended for a minute, and
the computer isn't on its battery ("waiting for mains power"). Whatever is
loaded is unloaded first, as a swap. A real request stops the step at once
(`why`: "a request came in"): a test load's unit is stopped, a fill's
connection closed (the engine stops), the test model unloads, and the
request is served; the step is redone after the next quiet minute. One
model at a time; others wait in order. AI off, or the director stopping:
it stops and nothing stays loaded. After every unload the director waits
(up to 20 s) for the cards' memory to come back before the next load.

**The reserve (AI-D13)** is read every second while a test load or a fill
runs: the screens' card under the reserve, or `MemAvailable` under 2 GiB,
ends the step at once and that size doesn't fit. A load that leaves the
screens' card under the reserve doesn't fit either.

**Quick** tries the presets (8K, 16K, 32K, 64K, 128K, 256K, 512K, 1M) up to
the trained maximum (and the maximum itself), upwards until one doesn't
load, downwards while nothing has fitted, then one halfway step between the
largest on the cards and the smallest that wasn't, and one between the
largest that loaded and the smallest that didn't (rounded down to 1,024).
At most 12 loads. Sizes within 1,024 tokens of each other count as the
same (llama.cpp rounds 1,010,000 up to 1,010,176).

| Engine | Quick | Thorough's request |
| --- | --- | --- |
| llama.cpp | A probe first: `llama-server` with **no `-c`**, `--fit on --fit-target LIST -lv 4`: `--fit` lowers the context to what fits with every layer on the cards and says so ("context size reduced from 1010000 to 475392"); that's the first answer on the cards, and the first guess. Then loads at `-c SIZE --fit on --fit-target LIST -lv 4`: with `-c` given, `--fit` moves layers to RAM instead of lowering it, so `offloaded N/M layers to GPU` says on the cards (N = M) or part in RAM; a load that stops ("failed to allocate buffer for kv cache") is too big. The per-device model, KV and compute buffers come from the unit's journal. | `POST /v1/chat/completions` (its answer has `timings`) |
| Ollama | `POST /api/generate {"model", "keep_alive": -1, "options": {"num_ctx": SIZE}}`, a temporary load that never changes the model's own size; `/api/ps`: `size_vram == size` is on the cards; Ollama's 500 is too big. Unloaded with `keep_alive: 0`. | `POST /api/generate` with `options.num_ctx` (speeds from `prompt_eval_count/duration`, `eval_count/duration`) |
| LM Studio | `lms load KEY --context-length SIZE` (from its docs): it doesn't say where the layers went, so only the size that loads at all. | chat |
| Project Maya | No reloads: one load at its set size, then `GET /api/context` (`kv_gb` at `kv_ctx`, `kv_ram_gb`): its cache grows linearly, so the largest size is where the VRAM above the reserve (1 GiB on other cards) and, for a streamed cache, the RAM above 2 GiB run out, capped by `tested` and `trained`. **Estimated**, one answer. | chat (it has `timings`); at a size other than its own, through `POST /api/context` (Maya saves a size that loads into its config), so its own size is loaded back afterwards, before unloading |
| Strata, vLLM | Not offered: "Strata manages its own memory", "vLLM sizes its own memory". | |

**Thorough** needs a Quick result that isn't old (or runs Quick first and
says so). At the size on the cards (or at all, when asked) it loads the
model and fills a quarter, half and the whole context less 1,024 tokens
with generated text: plain sentences from a small generator in the crate,
a number stated once near the start and a question about it at the end,
sized with the engine's `/tokenize` (llama.cpp, Maya) or a short request's
count (Ollama, LM Studio). It records the prompt and writing speeds and
whether the answer had the number ("answered, but didn't find the detail at
the start" isn't a failure). A crash or out-of-memory error at a length
means it doesn't fit there: one try halfway between the last length that
worked and it. Each length is a step.

**The result** (`calibration.json`, schema 1, written whole after every
step; one per model key and engine):

```json
{"schema": 1, "results": {"path:/models/m.gguf|llama-cpp": {
  "name": "qwen2.5-7b-instruct-1m-q4", "key": "path:/models/m.gguf", "engine": "llama-cpp",
  "mode": "quick", "finished": true, "date": 1797172000,
  "on_cards": {"context": 479232, "estimated": false,
               "cards": [{"pci": "0000:03:00.0", "used_mib": 12288, "free_mib": 6250, "display": true}],
               "ram_used_mib": 0, "engine": [{"device": "ROCm0", "pci": "0000:03:00.0", "model_mib": 642, "kv_mib": 9865, "compute_mib": 3002}],
               "screens_free_mib": 6250, "under_reserve": false, "notes": []},
  "at_all": {...},
  "tries": [{"context": 479232, "outcome": "on-cards", "seconds": 4.0, "cards": [...], "ram_used_mib": 0,
             "engine": [...], "screens_free_mib": 6250, "note": null}],
  "thorough_context": null, "rows": [{"length": 117504, "prompt_tokens": 117358, "prefill_tps": 1162.1,
             "generate_tps": 32.3, "answered": true, "found": true, "seconds": 102.0, "error": null}],
  "measured_against": {"engine_version": "1.0.0", "cards": [["0000:03:00.0", 20464], ["0000:11:00.0", 20464]],
                       "ram_total_mib": 126189, "reserve_mib": 3584, "model_bytes": 4683074144, "model_mtime": 1797160000},
  "notes": [], "quick_s": 25.2, "thorough_s": 0.0}}}
```

Outcomes: `on-cards`, `part-in-ram`, `fits` (placement unknown), `too-big`.
A result whose engine version, cards, total RAM (±512 MiB), reserve, or
model file (size, modification time) changed is **old** ("Measured before
… ; run it again.") and Gimbal Manager won't use it. Each answer keeps the
screens' card's free memory at that size, and says when it was under the
reserve (`under_reserve`). The engine's own count (llama.cpp's buffers) and
the cards' (sysfs) are both kept; when they differ by more than 10% a note
says so, and the cards' count is the one used.

## Settings (`settings.json`, schema 2)

Read, changed and written under an `flock` on `settings.json.lock` by both
the director and Gimbal Manager. A schema-1 file (AI2's) loads as schema 2
with the defaults.

```json
{"schema": 2,
 "folders": [{"path": "/run/media/kyle/990/Models", "by_hand": false}],
 "last_drive": "uuid", "per_drive": {"uuid": "/run/media/kyle/990/Models"},
 "maya_folder_added": true,
 "default_model": "qwen4-35b-a3b-q4",
 "models": {"qwen2.5-0.5b-instruct-q4": {"context": 16384, "always_load": true, "beside_others": true},
            "qwen3-8b-q4": {"context": 32768, "ollama_own_ctx": null}},
 "idle_unload_min": 15,
 "reserve_mib": 3584,
 "slow_when_busy": false,
 "tailnet": {"on": false, "key_sha256": null, "found_tools": true},
 "speech": {"to_text": {"on": false, "model": null},
            "aloud": {"on": false, "model": null, "voice": "af_heart"}}}
```

- `speech` (AI9): the two Speech switches; missing reads as both off.
  `settings.set {"speech": {"to_text" | "aloud": {"on"?, "model"?,
  "voice"?}}}` checks that `model` is a speech model of the right kind and
  `voice` one of that Kokoro model's voices.

- `idle_unload_min`: missing = this computer's default (off on desktops; on
  a laptop, 15 minutes while on battery); 0 = never.
- `slow_when_busy` (AI-D15): engines the director starts run in
  `background.slice` (from their next start; on Gimbal OS that slice has
  `CPUWeight=30` and no IO weight of its own); for Maya, its unit gets
  `CPUWeight=30 IOWeight=30` at runtime (`systemctl --user set-property
  --runtime`), else 100. Graphics-card priority isn't touched (HANDOFF-19).
- `tailnet` (AI5): the tailnet door's switch, the optional key's SHA-256
  (`key_sha256` null when off), and `found_tools` (r1: share tools found on
  this computer or added by hand with the other devices too; default true,
  and a missing field reads as true); see **Other devices (AI5)** below.

## The engines

| Engine | Load | Unload | Idle | Context |
| --- | --- | --- | --- | --- |
| llama.cpp | `systemd-run --user --collect --unit gimbal-ai-llama-cpp-NAME [-p BindsTo=gimbal-ai.service -p After=gimbal-ai.service] [--slice background.slice] llama-server -m MAIN [--mmproj P] -c CTX --host 127.0.0.1 --port PORT --alias NAME --no-webui --fit on --fit-target LIST`; ready on `GET /health` 200 | stop its unit | `GET /slots`: no slot processing | `-c` |
| Project Maya | not running: `gimbal-maya start NAME`; running another config: `POST /api/models/switch {"file": "NAME.json"}` (Maya starts again on it after the request in flight); ready when `/api/models` runs it and `/health` is ok | `gimbal-maya stop --when-idle` (exit 4: still answering) | `GET /status`: `busy` false, `queued` 0 | `POST /api/context {"max_context": N}` when it differs |
| Ollama | `POST /api/generate {"model", "keep_alive": -1}` | `keep_alive: 0` | the director's own count | the model's own `num_ctx`, set with `/api/create` (above) |
| LM Studio | `lms server start` when its server doesn't answer, then `lms load KEY --context-length CTX --identifier NAME -y` | `lms unload NAME` | the director's own count | `--context-length` |
| vLLM | like llama.cpp: `vllm serve PATH --host 127.0.0.1 --port PORT --max-model-len CTX --served-model-name NAME` | stop its unit | the director's own count | `--max-model-len` |
| Strata | none: forwarded only when its `/v1/models` lists the model | none | — | Strata's own |

Ports for engines it starts: the first free one in 13310–13399; none free is
an error, never a guess. The director may unload the engines it manages
even when the person started them (Maya from its launcher), and only while
they're idle; Strata manages itself, and anything that isn't an engine is
never stopped.

## The log

One line per event, tab-separated, `TIME\tevent\tKIND\tkey=value…`:

```text
2026-12-13T12:48:58Z	event	load	engine=llama-cpp	model=qwen2.5-1.5b-instruct-q4	context=32768	seconds=1.1	free_before_mib=158660	free_after_mib=155342	checked=true
2026-12-13T12:48:58Z	event	request	client=127.0.0.1:39458	route=/v1/chat/completions	model=qwen2.5-1.5b-instruct-q4	waited_ms=3245	first_ms=3315	total_ms=3315	status=200
```

Kinds: `start`, `stop`, `request`, `load`, `load-failed`, `unload`,
`idle-unload`, `leftover-stopped`, `context` (Ollama's size); calibration's
`calibrate-queued`, `calibrate-start`, `calibrate` (each step: `phase`,
`size` or `length`, `outcome`, `seconds`, each card's free MiB, RAM free;
Thorough's `prompt_tokens`, `answered`, `found` and speeds),
`calibrate-pause` (`why`), `calibrate-done`, `calibrate-stopped`,
`calibrate-failed`, `calibrate-put-back` (Maya's own size). Never message
text, and never the fill's text: only its length. AI2's removal lines
(`TIME\tremoved\t…`) share the file.

## Tools (AI8)

The director is also the **one tools address** (AI-D18): an app adds it once
and gets web search, page reading and a browser, plus every tool server the
person shares, without ever seeing a key.

### Routes

| | |
| --- | --- |
| `POST /mcp` | Every app, with the "Other apps" switches |
| `POST /mcp/<app>` | `opencode`, `claude-code`, `hermes`, `other`; `gimbal` is the assistant's, only with a running question's token (AI8d; 401 without). An unknown `/mcp/<x>` is 404 |
| `GET` / `DELETE` | 405: no server-to-client stream, no sessions |
| Limits | The same Host and Origin check as `/v1` (403), the same 64 MiB body cap (413) |

The body is one JSON-RPC request or notification; one JSON answer comes
back. The content type is the body's; `application/json` is sent even when
the app also accepts `text/event-stream`.

### Revisions

Three are spoken, on the same address, for a server and for the client side
of shared servers:

- **2026-07-28 (stateless):** every request carries
  `_meta.io.modelcontextprotocol/protocolVersion` (and `clientInfo`,
  `clientCapabilities`). `server/discover` answers `supportedVersions`,
  `capabilities`, `serverInfo` and the caching fields (`ttlMs`,
  `cacheScope`). The modern results also carry `resultType: complete`.
  `MCP-Protocol-Version` is checked: not one of the three gets 400 with the
  supported list (`-32022 UnsupportedProtocolVersionError`); `Mcp-Method`
  (and `Mcp-Name` on `tools/call`) must match the body (`-32020
  HeaderMismatch`).
- **2025-11-25 and 2025-06-18 (session):** `initialize` negotiates (either
  is accepted; anything else gets 2025-11-25), `notifications/initialized`
  is 2022; no `Mcp-Session-Id` is issued (the spec allows it), so every
  request without one is answered.

Methods: `server/discover`, `initialize`, `notifications/initialized`,
`ping`, `tools/list`, `tools/call`. Anything else gets `-32601`; a
`tools/call` whose arguments aren't an object, or whose tool is unknown or
switched off for the app, gets `-32602`. A tool that ran and failed is a
normal result with `isError: true` and one plain sentence.

A client tells the era from its own request; the director answers each
request by it. A client of shared servers does the opposite: it probes with
`server/discover` (HTTP: a modern request and inspects a 400 body; stdio:
the discover request) and falls back to `initialize`.

### Tools

The director's own, each listed only while something set up backs it:

| Tool | Backed by | Annotations |
| --- | --- | --- |
| `web_search {query, max_results}` | the default search tool | `readOnlyHint`, `openWorldHint` |
| `read_page {url, offset}` | the default page reader; 40,000 characters, then a line with the next offset | `readOnlyHint`, `openWorldHint` |
| `browser_open {url}` | Camofox | `openWorldHint` |
| `browser_snapshot {tab, offset}` | Camofox | `readOnlyHint`, `openWorldHint` |
| `browser_click {tab, ref or selector}` | Camofox (a new page's address is checked) | `openWorldHint` |
| `browser_type {tab, text, ref or selector, press_enter}` | Camofox | `openWorldHint` |
| `browser_scroll {tab, direction, amount}` | Camofox | `openWorldHint` |
| `browser_back {tab}` | Camofox | `openWorldHint` |
| `browser_close {tab}` | Camofox | `openWorldHint` |

Every shared server's tools are `<server>_<tool>`, cut to 64 characters,
letters, digits and `_` only. Each app's switched-off names are left out.
The app's list is the same for the life of the request; there is no
`listChanged` (without a stream there is nothing to push).

`web_search` also returns `structuredContent {results: [{title, url,
snippet}]}`; `read_page` returns `{title, url, offset, total, next_offset}`;
`browser_open` returns `{tab_id, url}`.

### What backs which

- **`web_search`:** the default search tool. SearXNG when it's set up (free
  and private), else the first with a key in Tavily, Brave, Exa, Firecrawl
  order. The person's pick in the Tools section wins when it can search.
- **`read_page`:** the default page reader, local first (Firecrawl on this
  computer or the person's own, AI8c, then Camofox), then online Firecrawl,
  Tavily, Exa. The person's pick wins.
- A failure is that tool's reason in plain words; the director never tries
  the next silently.
- Time limits: 30 s for search, 90 s for reading, 60 s per browser action,
  120 s for a forwarded call; past that, `isError` with "… didn't answer in
  N seconds."

### The address guard

`read_page` and `browser_open` open only `http` and `https` pages, and only
addresses the model asked for. Loopback, link-local, private ranges (10/8,
172.16/12, 192.168/16, fc00::/7), Tailscale's 100.64/10 and the reserved
documentation ranges are refused: "Gimbal's tools don't open pages on this
computer or your home network." Every address a host resolves to is checked.
Camofox's final address after a redirect is checked too (`browser_open`,
`browser_click`, `browser_back`), and a refused tab is closed. It is a
guard, not a promise: DNS can change between the check and the fetch.

The director's own connections to tools set up in Gimbal (SearXNG on
127.0.0.1:13301, Camofox on 127.0.0.1:13302, Firecrawl on this computer's
socket or the person's own Firecrawl) are never checked; those addresses
come from `tools.json`, not from the model. Where a Firecrawl page ended up
is checked (AI8c, below).

**Let tools open pages on this computer and home network** (off by default)
skips the check. It is `/etc/gimbal/ai-tools.json` (`{"local_pages": true}`),
owned by root, mode 0644, written by gimbald after polkit's
`io.github.kcanady21.gimbal.ai-local-pages` (`auth_admin`, the password every
time). The director only reads it and re-reads it when it changes; a missing
or unreadable file means off. It is never taken from `tools.json`. With it
on, `tool` log lines for local addresses carry `local=true`.

### `tools.json` (schema 1)

`~/.config/gimbal-ai/tools.json`, read and written under an `flock` on
`tools.json.lock` by both Gimbal Manager and the director. No key is ever in
it, only whether one exists.

```json
{"schema": 1,
 "ready": {"searxng": {"on": true}, "camofox": {"on": true},
           "tavily": {"key": true}, "brave": {"key": false}, "exa": {"key": false},
           "firecrawl": {"key": true, "url": null}},
 "default_search": "searxng", "default_read": "camofox",
 "shared": [{"id": "artcraft", "title": "ArtCraft", "from": "claude-code",
             "command": "/home/kyle/.config/ArtCraft/mcp/bin/craft-ai-mcp", "args": ["--stdio"],
             "env": {"PLAIN": "/value"}, "env_keys": ["SOME_TOKEN"],
             "url": null, "headers": {}, "header_keys": []}],
 "apps": {"opencode": {"off": ["artcraft_generate_image"]}, "claude-code": {"off": []},
          "hermes": {"off": []}, "other": {"off": []}}}
```

- Firecrawl on this computer is its own entry, `firecrawl-local` (AI8c,
  below); `firecrawl` is online Firecrawl and only ever has a key.
- `env_keys` and `header_keys` name keyring entries for a shared server; its
  plain values stay in `env` and `headers`.

### Keys

Each tool key is a keyring entry made with `secret-tool` (attributes
`service gimbal-ai-tool`, `tool <id>`, `name <ENV_NAME>`). The director reads
it with `secret-tool lookup` through a pipe and keeps it in memory for at
most 60 seconds. A key is never on a command line, in a file, in the log or in
an error. Gimbal Manager writes and deletes keys; the director only reads
them.

### Shared servers

- A command server is a child process of the director, `newline-delimited
  JSON-RPC` on stdin/stdout, started on first use, in the person's home
  folder. Its keyring values are given in its environment, never on its
  command line.
- An address server (`url`) is called over HTTP, with its headers' values
  from the keyring.
- Each `tools/list` answer is kept in
  `~/.local/state/gimbal-ai/tool-lists.json`, keyed by the command and its
  file's modification time (and the URL), so listing tools doesn't start every
  server.
- A server stops after 10 minutes unused, and when the director stops. Its
  error output is kept in memory (the last 50 lines) for Test and error
  messages, never in the log file.
- A forwarded call passes the arguments byte for byte to the server under its
  own name. A server that died is started again once, then the call fails with
  its last error lines.

### Local tools

SearXNG and Camofox are Gimbal recipes (gimbal-nix `recipes/searxng.nix`,
`recipes/camofox.nix`) with user units gated by a marker:

| | Unit | Marker | Address |
| --- | --- | --- | --- |
| SearXNG | `gimbal-searxng.service` | `~/.config/gimbal-ai/tools/searxng.on` | `http://127.0.0.1:13301` |
| Camofox | `gimbal-camofox.service` | `~/.config/gimbal-ai/tools/camofox.on` | `http://127.0.0.1:13302` |

A marker exists only while AI is on and the recipe is installed. With AI off,
every marker goes and every unit stops. Each app gets its own Camofox
`userId` (`gimbal-<app>`), so apps share no cookies or tabs; the director
closes a tab after 10 minutes unused.

### The socket

Protocol stays version 1; AI8 adds:

- **`tools`** → `{tools: [...], default_search, default_read, address,
  local_pages}`. Each ready-made tool has `id`, `set_up`, and for local ones
  `running` and `address`; each shared one has `shared: true`, `title`,
  `from`, `command`, `args`, `url`, `running`, `error`, `tool_count` and
  `backs`.
- **`tools.test {id}`** → `{ok, message, ms}`: one search for "Gimbal OS", a
  read of `https://example.com`, Camofox's open–read–close, or a shared
  server's start and list ("ArtCraft offers 12 tools").
- **`tools.found`** → `{servers: [{app, id, title, command, args, env,
  env_keys, url, headers, header_keys}], errors}`: what other apps have
  registered (Claude Code's user-level `mcpServers`, OpenCode's `mcp`,
  Hermes's `mcp_servers`), entries pointing at the director skipped. It reads
  those files and never writes them.
- **`tools.list {app, all}`** → `{app, tools: [{name, title, description,
  description_chars, enabled}], count, description_chars, about_tokens}`.
  `all` includes the app's switched-off tools (Choose tools…).

### The `tool` log line

One line per tool call, after it ends:

```text
2026-12-13T20:10:28Z	event	tool	app=opencode	tool=web_search	answered=searxng	ms=945	ok=ok
```

`app`, the tool's name, which tool answered, milliseconds, and `ok=ok` or
`ok=error` (`local=true` when the administrator's switch let it open a local
address). Never the query, the URL, the page text or the arguments.

## Added tools (AI8b)

**Add a tool…** takes tools from the official MCP Registry, or a command, an
address or a JSON block pasted in. The director plans, installs, pins and
runs them; Gimbal Manager shows the plan, asks, stores keys and calls the
methods below. The Registry is `https://registry.modelcontextprotocol.io/v0.1/servers`
(`search`, `version=latest`, `limit`, `cursor`); `GIMBAL_AI_REGISTRY_URL`
overrides it for tests. Only entries whose status is `active` are shown.

### Plans

A plan (the `tools.plan` result) carries `id`, `title`, `description`,
`version`, `kind` (`npm`, `pypi`, `oci`, `program`, `url` or `unsupported`),
`package`, `source` (`registry` or `pasted`), `registry_name`, `publisher`,
`vouches`, `repository`, the exact `command` shown in the dialog, `program`,
`args` (with `{setting}` placeholders), `url`, `settings`, `access`,
`leaves_out`, `other_ways`, and `blocked` / `blocked_code` when it can't be
added. `settings` are `{name, description, required, secret, secret_guessed,
default, choices, file_path, format, local_note, target (env|header|arg),
target_name, value_template, boolean}`. `local_note` is set when the plan is
made for a default that points at this computer or the home network.
Decisions follow AI8b's T1–T2:

- Registry order: npm, PyPI, Docker (when Gimbal's Docker recipe is
  installed), then a `streamable-http` remote. `sse` says it uses an older
  connection Gimbal doesn't support; `mcpb` and `nuget` say not supported
  yet; a package whose local transport is `streamable-http` says it runs as
  a small web server, which Gimbal doesn't run yet.
- An unpinned `npx`/`uvx`/`image:latest` is resolved to the current version
  at plan time (npm and PyPI metadata through `net.rs`; Docker's manifest
  digest). A Registry package's version is always pinned.
- `isSecret`, and any setting whose name or description says key, token,
  secret or password, defaults to the keyring; Gimbal Manager can untick
  "Keep in the keyring". `format: filepath` settings get a folder chooser
  and a folder grant.
- A remote whose probe gets 401 with `WWW-Authenticate … resource_metadata`
  is `blocked_code: sign_in`: "This tool needs you to sign in, which Gimbal
  can't do yet."
- A setting whose value is an address on this computer, the home network or
  Tailscale gets a note under it naming the "Can reach programs on this
  computer and your home network" grant; the grant is never turned on for
  the person. Only values that look like an address are checked: those with
  `://`, an IP address or `host:port`, `localhost`, `*.localhost` or
  `*.local`. A name without a dot counts as local only when the setting's
  name or description says url, host, address, server or endpoint (or its
  format is `uri`). Secret settings are never checked. The director does any
  DNS lookup once when it makes the plan and sets `local_note` on the
  setting; Gimbal Manager's live check while typing is lookup-free.
- Pasted forms: `npx -y pkg`, `npx pkg@1.2.3 --flag`, `uvx pkg`,
  `uvx --from pkg cmd`, `docker run …`, a bare program path, an
  `https://…` address, Claude Desktop's `{"mcpServers": …}`, VS Code's
  `{"servers": …}` and a single `{"command","args","env"}` object. Anything
  else is blocked with "Gimbal can't tell what this runs." and what it could
  read. Docker options from a pasted command or a Registry OCI entry are
  never passed and are listed under "What Gimbal leaves out".

### `tools.json` (schema 2) and `pin.json`

Schema 2 adds `added` (schema 1 loads as schema 2 with `added: []`):

```json
{"schema": 2,
 "ready": {}, "default_search": null, "default_read": null, "shared": [], "apps": {},
 "added": [{"id": "server-filesystem", "title": "Filesystem",
            "source": "registry", "registry_name": "io.github.modelcontextprotocol/server-filesystem",
            "version": "2.4.3", "pin": "2.4.3:0de95e3719353daa",
            "kind": "npm", "package": "@modelcontextprotocol/server-filesystem",
            "command": "node", "args": ["node_modules/@modelcontextprotocol/server-filesystem/./dist/index.js", "/home/kyle/Notes"],
            "env": {}, "env_keys": [], "url": null, "headers": {}, "header_keys": [],
            "grants": {"folders": [{"path": "/home/kyle/Notes", "write": false}],
                       "desktop": false, "local_network": false}}]}
```

Each added tool has `~/.local/share/gimbal-ai/tools/<id>/` with the installed
package, `home/` (the sandbox's HOME) and `pin.json`. The director keeps its
own copy of `pin` in `tools.json` (set after install, update and change; a
schema-2 file from 9a9fb3a without it takes it once from `pin.json`), and
binds `pin.json` read-only over the tool folder inside bubblewrap:

```json
{"schema": 1, "id": "server-filesystem", "version": "2.4.3", "kind": "npm",
 "package": "@modelcontextprotocol/server-filesystem", "source": "registry",
 "registry_name": "io.github.modelcontextprotocol/server-filesystem",
 "pin": "2.4.3:0de95e3719353daa", "npm_integrity": "sha512-…",
 "pypi_hashes": {"mcp_server_time-….whl": "…", "….tar.gz": "…"},
 "docker_digest": "ghcr.io/…@sha256:…",
 "command": "node", "args": ["…"], "args_template": ["…", "{allowed_directory}"],
 "values": {"allowed_directory": "/home/kyle/Notes"},
 "settings": [ … ], "installed_at": 1797351585}
```

- **npm:** `npm install --save-exact NAME@VERSION` (caches inside the tool's
  folder), started as `node` on the package's own `bin`, never `npx`.
- **PyPI:** `uv venv` with Nix's Python (`UV_PYTHON_DOWNLOADS=never`) and
  `uv pip install NAME==VERSION`; started from `.venv/bin/<script>`.
- **Docker:** `docker pull IMAGE:TAG` once; always run as
  `IMAGE@sha256:…` with `--pull never`.
- **program/url:** no package; the program path and args or the address.

The `pin` string is the version plus a fingerprint of the recorded artifact
and command line. Installs run in the sandbox too and delete the folder on
failure (an update installs beside the old folder, swaps, then deletes the
old one). Output streams as events; the last 50 lines go in a failure.

### The sandbox

Each added command tool runs in bubblewrap inside pasta:

```text
pasta -q --config-net --no-map-gw -T none -U none --dns-forward 192.0.2.3 -- sh -c '
  ip route add unreachable ROUTE …; ip -6 route add unreachable fc00::/7
  # plus table 4242 + "ip rule add priority 4242 to ROUTE lookup 4242"
  # (so a connected home /24 or ULA doesn't beat the blocked range)
  exec bwrap …'
```

`ROUTE` is 10.0.0.0/8, 172.16.0.0/12, 192.168.0.0/16, 100.64.0.0/10 and
169.254.0.0/16. Pasta maps no host loopback (`--no-map-gw`), forwards no ports from the
host (`-T none -U none`), and with `-t none -u none` also binds none of the
tool's own listening ports on this computer. The sandbox gets a generated
`/etc/resolv.conf` naming `192.0.2.3` (pasta's `--dns-forward` address),
never the host's as it is; pasta forwards those queries to the host's own
resolver, so Tailscale MagicDNS (`100.100.100.100`, `fd7a:115c:a1e0::53`), a
loopback resolver and a router all keep working.

Bubblewrap gets `--die-with-parent --new-session --unshare-all --share-net
--cap-drop ALL` and binds:

- `/nix` read-only and `/run/current-system` read-only (nix-ld's loader and
  libraries); `/proc`, a fresh `/dev` and a private `/tmp`;
- the few `/etc` files: certificates, hosts, passwd, group, nsswitch.conf,
  and the generated resolv.conf; `/bin/sh`, `/usr/bin/env` and the nix-ld
  loader;
- granted folders (`--ro-bind`, or `--bind` when write was granted);
- an empty tmpfs over `XDG_RUNTIME_DIR` (the keyring, D-Bus and the
  director's socket), after the grants, so a broad folder grant can't expose
  it;
- an empty tmpfs (or empty file) over every AI-D23 secret that exists:
  `~/.ssh`, `~/.gnupg`, `~/.local/share/keyrings`, browser profiles,
  `~/.config/gh`, `~/.claude`, `~/.claude.json`, OpenCode's and Hermes's
  data, `~/.config/gimbal-ai`, `~/.local/share/gimbal-ai` — after the
  grants and before the tool's own folder, so its folder stays visible and
  other tools' folders don't;
- the tool's own folder read-write, with `HOME` set to `home/` inside it,
  then `pin.json` read-only over itself.

`tools.add` and `tools.change` refuse a folder grant that is `/`, `/proc`,
`/sys`, `/dev`, `/nix`, `/etc` (or inside them), `/run` itself and anything
inside it except drives under `/run/media/<user>/<drive>` at the drive level
or below (`/run/media` and `/run/media/<user>` are still refused), or that is
or contains `XDG_RUNTIME_DIR`: "Gimbal can't give a tool this folder: it
holds parts of the system the sandbox keeps away from tools." The UI's
folder choosers refuse them too.

The environment is cleared by the director and has exactly `PATH`, `HOME`,
`LANG`, `SSL_CERT_FILE`, nix-ld's `NIX_LD` and `NIX_LD_LIBRARY_PATH`, and
the tool's settings. There is no `XDG_RUNTIME_DIR` unless "Can open
windows" is granted; then only the Wayland socket is bound at
`/run/gimbal/xdg/wayland-0` and `XDG_RUNTIME_DIR`/`WAYLAND_DISPLAY` point at
it. A key is never in argv: secret values travel in the child's environment.

"Can reach programs on this computer and your home network" turns off the
network namespace: bubblewrap keeps the host's plain shared network (and its
resolv.conf), so loopback, the home network and Tailscale work. Docker
tools are fenced by their container and always use Docker's own network:

```text
docker run -i --rm --init --pull never --cap-drop ALL --security-opt no-new-privileges \
  -e NAME … -v GRANTED[:ro] COVERS… IMAGE@sha256:… ARGS…
```

`-e NAME` passes each setting's value through the director's environment for
that one command, never on the command line; `-v` is only for granted
folders; the entry's own Docker options are never used. For every AI-D23
secret path that exists inside a granted folder, covers follow the grants:
`--mount type=tmpfs,destination=PATH` for a folder and
`-v EMPTY_FILE:PATH:ro` for a file (the empty file is in the tool's own
folder). A Docker tool granted the home folder therefore doesn't see `~/.ssh`
or the keyrings.

**Run without the sandbox** is stored in the root-owned
`/etc/gimbal/ai-tools.json` as `unsandboxed: [{id, pin}]`, written by gimbald
after polkit's `io.github.kcanady21.gimbal.ai-unsandboxed-tool` (`auth_admin`,
the password every time). Turning it off removes every entry for that id.
The director runs outside the sandbox only when the id and that pin both
match the copy in `tools.json` **and** the tool folder's `pin.json` still
holds the same pin; a tool that rewrites `pin.json` stays in the sandbox
(and its row says "This tool's files changed since it was added. It runs in
the sandbox."). An update or a changed command/args changes the pin and puts
it back in the sandbox. Missing or unreadable means every added tool is
sandboxed. The warning says that without the sandbox the tool can read and
change everything the account can, including saved passwords.

**Blocked local connections.** If a sandboxed added tool without the grant
fails a call or exits and its text or last stderr has one of step 0's
recorded texts — `ECONNREFUSED`, `Connection refused`, `Network is
unreachable`, `No route to host`, `EHOSTUNREACH`, `All connection attempts
failed` or `Connect call failed` — the director appends to the result "This
tool was blocked from reaching a program on this computer or the home
network. The person can allow it in Settings → AI & Agents → Tools." It
says "was blocked" only when the text names an IP address or host that is
local; otherwise it says "may have been blocked". Ordinary outages such as
"Failed to connect … Connection timed out" or a 500 add nothing. It sets
the row's error to `Blocked from reaching this computer or your home
network` and adds `blocked=local` to the `tool` log line. With the grant on,
or for an unsandboxed tool, nothing is added.

### Socket methods and events (AI8b)

Protocol stays version 1:

- **`tools.registry {query, cursor}`** → `{entries: [{name, title,
  description, publisher, version, repository, ways, how}], next_cursor,
  count}` in short form; non-active entries are left out.
- **`tools.plan {registry: {name, version?}} | {pasted: TEXT}`** → the plan
  above.
- **`tools.add {plan, values, grants}`** → `{job, id}` at once, then events
  `tools.add.progress {job, id, line}`, `tools.add.done {job, id,
  tool_count, title, version, removed_keys}` or `tools.add.failed {job, id,
  message, lines}`. Secret values are not sent; Gimbal Manager has already
  stored them in the keyring under the names the plan gave.
- **`tools.update.check {id}`** → `{newest: true, message}` or `{newest:
  false, plan, changes: [plain sentences]}`.
- **`tools.update {id, plan, values, grants}`** → the same job with
  `tools.update.progress`, `tools.update.done`, `tools.update.failed`; the
  new version is installed beside the old, swapped and the old deleted.
- **`tools.change {id, values, grants}`** → `{ok: true}`: settings and
  access after adding; the server restarts on next use.
- **`tools.remove {id}`** → `{removed: true, id, keys: [names]}`: stops it,
  deletes its folder, removes its Docker image when no other tool uses it,
  and names the keyring entries Gimbal Manager then deletes.
- **`tools`** also lists each added tool with `added: true`, `version`,
  `kind`, `source`, `package`, `command`, `args`, `url`, `env_keys`,
  `header_keys`, `grants`, `pin`, `sandboxed`, `settings`, `values`,
  `args_template`, `running`, `error` and `tool_count`. Added tools appear
  in `tools.list` as `<id>_<tool>` and in Choose tools… per app.

New log kinds, never carrying values: `tool-added`, `tool-updated`,
`tool-removed` with `id`, `kind`, `version`, `folders`, `folders_write`,
`desktop`, `local_network`; `tool-install-failed` with `id`, `kind`,
`version`, `reason`. The `tool` line is unchanged except for `blocked=local`.

## Firecrawl on this computer (AI8c)

`read_page`'s first choice when it's set up: Firecrawl reads a page into
clean text, running its scripts in Camoufox (the browser Camofox uses), on
this computer. Offered at 32 GB of memory and above (AI-D21); it reads pages
only (no search, crawl or extract).

### The entry

```json
"ready": {"firecrawl-local": {"on": true,
                              "url": "unix:/run/user/1000/gimbal-firecrawl/api.sock"},
          "firecrawl": {"key": true}}
```

- `url` is `unix:<socket>` for Gimbal's own stack, or the `http(s)://`
  address of the person's own Firecrawl ("Use my own Firecrawl…").
- A `ready.firecrawl.url` from an older file moves to `firecrawl-local` on
  load; an entry already there wins.
- Keys: Gimbal's own takes none. The person's own may have one: keyring
  `tool firecrawl-local`, `name FIRECRAWL_API_KEY`. Online Firecrawl's key
  (`tool firecrawl`) is only ever sent to `api.firecrawl.dev`.

### Gimbal's own stack

gimbal-nix's `firecrawl` recipe (it sets up Docker for the same people) and
`packages/firecrawl`:

| | |
| --- | --- |
| Unit | `gimbal-firecrawl.service` (user), started with AI |
| Marker | `~/.config/gimbal-ai/tools/firecrawl.on` |
| Way in | `$XDG_RUNTIME_DIR/gimbal-firecrawl/api.sock`, mode 0600, owned by the person |
| Settings | `~/.config/gimbal-ai/tools/firecrawl/env` (0600, the database password) |
| Images | `gimbal-firecrawl/*`, loaded from the Nix store, never pulled |

- Firecrawl's own images (API, NuQ PostgreSQL, Redis, RabbitMQ) are pinned
  by digest; Firecrawl's browser service is replaced by Gimbal's Camoufox
  stand-in, which answers the same `POST /scrape` and `GET /health`.
- Nothing is published. A `socat` gate, running as the person, joins the
  socket to the API. PostgreSQL, Redis, RabbitMQ and the gate are on an
  internal Docker network; only the API and the stand-in reach the internet.
- The stand-in sends every request Camoufox makes (the page, redirects,
  images, scripts, websockets) through its own proxy, which resolves each
  address and refuses this computer, the home network and Tailscale
  (Gimbal's `blocked_ip` ranges). That holds whatever the local-pages switch
  says: in Docker, "this computer" is the container.

The director reaches it with `curl --unix-socket` (`net.rs`: an address
`unix:<path>.sock/rest` is the socket and `http://localhost/rest`).

### Reading

- `POST /v2/scrape {url, formats: ["markdown"], onlyMainContent: true}`.
- The page's address is `data.metadata.url` (where it ended up), else
  `sourceURL`. With the local-pages switch off, a page that ended up on this
  computer or the home network is refused: "That page moved to an address on
  this computer or your home network, which tools may not open."
- Firecrawl answers 200 with the page's own failure in `metadata`: a refusal
  by the stand-in ("resolves to a private/internal address") is the address
  guard's answer; "navigation to private/internal resource" is the moved
  answer; a site's error with no text is "… couldn't read that page: the site
  answered N." Firecrawl's own "couldn't read" (`SCRAPE_ALL_ENGINES_FAILED`,
  HTTP 500) is "… couldn't read that page: the address may be wrong, or the
  site didn't answer."; its time-out (`SCRAPE_TIMEOUT`) is "… gave up on that
  page: it took too long to load."
- Not running: "Firecrawl on this computer isn't running. It starts with AI;
  check its row in Settings → AI & Agents → Tools." The person's own not
  answering: "Your own Firecrawl didn't answer at its address."
- With the local-pages switch on, a page on this computer or the home
  network goes to Camofox when it's set up (the `tool` line says
  `answered=camofox local=true`); without Camofox: "Firecrawl on this
  computer can't open pages on this computer or your home network. Camofox
  can: set it up in Settings → AI & Agents → Tools." The person's own
  Firecrawl gets such a page as it is.

### The socket's `tools` row

`{id: "firecrawl-local", set_up, on, key, url, own, address, running,
backs: ["read_page"]}`: `own` is false for Gimbal's stack, whose `address`
is null (it has none to show); `running` is `GET /health/liveness`
answering 200 within 2 seconds. `tools.test {id: "firecrawl-local"}` reads
`https://example.com` through it; `tools.test {id: "firecrawl"}` uses online
Firecrawl only.

## The assistant (AI8d)

The director runs Gimbal's own assistant (AI-D20, AI-D23): the Ask page's
questions, and Gimbal's fixed jobs when they may use the web through
Gimbal's tools. Gimbal Manager only talks to the socket and shows the
events. The provider is read from `~/.config/gimbal/agents.json` (D16's
file) at each question.

### Socket methods and events

Protocol stays version 1. A question answers `{id}` at once; everything
after comes on the `events` stream, each event carrying `id` (and `job`):

- **`assistant.ask {messages: [{role: "user"|"assistant", text}], web}`**:
  the Ask page's conversation so far, its last message the person's new
  question. Refused with plain words when AI is off, `ask` is switched off
  (D16), or the provider isn't set up. `web` is the page's choice; `web` in
  `agents.json` set to `never` always wins.
- **`assistant.run {system, schema, user, web}`**: one fixed job (where a
  `.deb` publishes updates), answered in `schema`'s form.
- **`assistant.answer {id, ask, answer, folder}`**: `once`, `always`,
  `not_now` or `never` for a change. `folder` (Always and Never) must hold
  the file and be its own folder or a folder in the home folder.
- **`assistant.stop {id}`**: the question ends as "Stopped."; a change
  waiting for an answer is Not now; an agent program is killed.
- **`assistant.log`** → `{lines: [{time, kind, path, job, answer, undo,
  can_undo, reason}]}`: the last 200 file lines, newest first.
- **`assistant.models {provider, endpoint}`** (AI8e F2) → `{models:
  [ids, sorted], listed, endpoint}`: the models a provider offers, for the
  Assistant page's drop-down. `compatible` asks `endpoint` + `/models`,
  then with `/v1` added (a trailing `/`, `/models` or `/chat/completions`
  is taken off; no scheme means `http://`); `endpoint` in the answer is
  the address that answered. `openai` and `anthropic` ask their own
  `/v1/models` with the saved key. The key goes only as a header, through
  curl's standard input. A 404 is `listed: false` (the server has no list:
  type the name); 401/403 is "The server refused the key."; nothing
  answering is "Couldn't reach HOST.". 10 seconds at most.
- **`assistant.undo {undo, force}`** → `{undone: true, path}`, or
  `{undone: false, changed_since: true, path}` when the file changed after
  the assistant's change (the page asks, then sends `force`). A file the
  assistant made is removed.

Events: `assistant.step {line}` for each tool used ("Read …", "Searched the
web: …"); `assistant.approve {ask, path, folder, home, diff, new}` before a
change; `assistant.answered {ask}`; then `assistant.done {text}` (ask) or
`{value}` (run), or `assistant.failed {message}`.

### Providers

- **Anthropic** (`/v1/messages`, `tool_use`/`tool_result`), **OpenAI**, an
  **OpenAI-compatible server** and **Local AI** (the director's own
  `http://127.0.0.1:13300/v1/chat/completions`; `tool_calls` and `tool`
  messages): the director runs the loop and calls the tools in-process.
  Keys come from the keyring where Gimbal Manager keeps them (`application
  gimbal-manager provider <id>`), through curl's standard input; never
  logged, put in an event or given to a tool. Thinking: `low` is
  `effort`/`reasoning_effort` low, `off` is `none` (Claude: low).
- **Claude Code** and **OpenCode**: the program runs once in an empty folder
  of its own (`$XDG_RUNTIME_DIR/gimbal-ai/assistant/<id>/work`, 0700,
  deleted after), the conversation so far as one message on standard
  input, its own tools off, and one MCP server, `/mcp/gimbal` with the
  question's token, in a 0600 file (never on the command line):
  - Claude Code: `-p --tools "" --restricted --strict-mcp-config
    --mcp-config <file> --allowedTools mcp__gimbal --disable-slash-commands
    --permission-mode dontAsk --no-session-persistence --output-format json
    --system-prompt …` (`--json-schema` for a fixed job, `--model`,
    `--effort low`);
  - OpenCode: `run --standalone --archived --agent gimbal-assistant
    --format json` with `OPENCODE_CONFIG` naming a file whose agent's
    permission is `{"*": "deny", "gimbal_*": "allow"}` and whose only MCP
    server is `gimbal` (remote, with the `Authorization` header).
  The programs are looked for on `PATH`, `~/.local/bin`, `~/.opencode/bin`,
  `~/.claude/local`, `~/.npm-global/bin`, `~/.bun/bin`,
  `/etc/profiles/per-user/$USER/bin` and `/run/current-system/sw/bin` (the
  unit's own `PATH` is short).
- **Limits:** 25 tool calls (then no tools are offered and the model
  answers with what it has), 10 minutes a question. A tool's answer is cut
  to 20,000 characters. When the conversation would pass 80 % of the
  model's context (Local AI's from `models`; 200,000 tokens online; about 4
  characters a token), the oldest tool answers are taken out, with a step
  line saying so. A fixed job whose answer isn't in its form after using
  tools is asked once more, with no tools, for the form.

### `/mcp/gimbal`

Only for a running question: `Authorization: Bearer <token>` (64 hex
characters, made per question, gone when it ends); anything else is 401.
`tools/list` gives the question's tools:

- the `gimbal` switches' tools (`tools.json` `apps.gimbal`: the director's
  own tools are on unless in `off`; shared and added tools are off unless
  in `on`), the web tools (`web_search`, `read_page`, `browser_*`) only when
  the question may use the web;
- the file tools, when the person gave any access (read-all, or a folder to
  read or change).

Every call counts against the 25, makes a step line and is logged
(`tool app=gimbal …` for the others, as AI8's).

### The file tools

`files_list {path, offset}` (500 a page; secrets left out and counted),
`files_search {query, path, names_only, offset}` (Gimbal's own walk: names,
or text in files under 1 MB, binary files skipped; `.git`, `node_modules`,
`.cache`, `target`, `.npm`, `.cargo` and the Nix store not searched; at
most 200 matches and 20 seconds), `files_read {path, offset}` (text only,
20,000 characters a call), `files_edit {path, old, new}` (`old` exactly
once) and `files_write {path, content}`. No delete, move or run.

Every call checks, in order:

1. AI is on.
2. The path: `~` and relative paths are the home folder's; `..` taken out;
   symlinks followed (a new file: its real folder plus its name).
3. **Never readable**, whatever the switch: AI8b's secrets list
   (`secrets.rs`), `~/.password-store`, `~/.config/Bitwarden`,
   `~/.config/1Password`, Bitwarden's Flatpak data, `~/.local/share/KeePassXC`,
   any `.env` or `.env.*` anywhere, `*.kdbx`, `/proc`, `/sys`, `/dev`, `/run`
   but `/run/media`, and the person's `never_read`.
4. **Never writable**: `~/.config/gimbal`, `~/.config/gimbal-ai`,
   `~/.local/share/gimbal-ai`, `~/.local/state/gimbal-ai`.
5. **Reading**: `read_all`, or a folder answered `read` or `write` (the
   longest folder that holds the path decides).
6. **Writing**: a folder answered `write` (ahead of time, or Always) writes
   without asking; `never` refuses without asking; anything else is asked.
7. The person's own permissions: `/etc`, `/nix`, `/usr`, `/boot`, `/var`,
   `/opt`, `/srv`, `/root` answer "This is a system file… changes through
   Gimbal Manager's Settings or `gimbal apply`"; elsewhere "The person's own
   account can't change this file…".

A change waits for the answer at most 10 minutes (then Not now). Before it
is written, the old file is kept in
`~/.local/state/gimbal-ai/assistant/undo/<time>-<n>/` (`old`, and
`meta.json` with the path, mode, whether it existed and the new content's
fingerprint; 0700/0600), at most 200 changes and 30 days. The file is
written whole (a temporary file beside it, then a rename; in place when
the folder doesn't allow a new file), keeping its mode.

### `assistant.json` (schema 1)

`~/.config/gimbal-ai/assistant.json`, under an `flock` on
`assistant.json.lock`. Gimbal Manager writes it; the director only for an
approval's Always or Never. Missing, unreadable or newer: no access.

```json
{"schema": 1, "read_all": false,
 "folders": [{"path": "/home/kyle/Documents/Notes", "access": "read"},
             {"path": "/home/kyle/.config/mango", "access": "write"},
             {"path": "/home/kyle/Music", "access": "never"}],
 "never_read": ["/home/kyle/Private"]}
```

### The log

Never contents, search text or a question:

```text
…	event	file-read	job=a3	path=/home/kyle/.config/mango/config.conf
…	event	file-search	job=a3	path=/home/kyle
…	event	file-list	job=a3	path=/home/kyle/.config
…	event	file-write	job=a3	path=/home/kyle/.config/mango/config.conf	answer=once	undo=1797300000-4
…	event	file-refused	job=a3	path=/home/kyle/.ssh/id_ed25519	reason=secret
…	event	file-undo	path=/home/kyle/.config/mango/config.conf	undo=1797300000-4
…	event	assistant	job=a3	kind=ask	provider=local-ai	web=false	calls=3	ms=8123	ok=ok
```

`answer` is `once`, `always` or `ahead`; `reason` is `secret`,
`never-write`, `no-access`, `never`, `not-now`, `system` or `permission`.

## Other devices (AI5)

**Use from my other devices** lets a phone or laptop reach the director
through Tailscale only, off by default (AI-D5). It is never Funnel and never
plain LAN. The director owns both the door and the `tailscale serve` rule
(AI-D11), so it works without Gimbal Manager.

### The door

The director keeps `127.0.0.1:13300` as it is. While the switch is on, it
also listens on `127.0.0.1:13304` (loopback only, never `0.0.0.0` and never
the Tailscale address), and stops listening when the door closes. `tailscale
serve` points at that loopback port:

```text
tailscale serve --bg --https=443 http://127.0.0.1:13304
```

A Unix socket target needs root (`sending serve config: 401 Unauthorized:
must be root to serve a path or Unix socket`), and Gimbal never runs as root
for this; Tailscale's operator may serve a local HTTP port, so the door is a
loopback port. Our rule means 443's `/` proxies to exactly
`http://127.0.0.1:13304` (serve status may also write `127.0.0.1:13304` or
`http://localhost:13304`).

Every connection on `127.0.0.1:13304` is checked by the connecting socket's
owner: the director reads `/proc/net/tcp` (and `/proc/net/tcp6`, for
IPv4-mapped addresses) and finds the established row whose local address is
`127.0.0.1:<the connection's client port>` and whose remote address is
`127.0.0.1:13304`, then takes its `uid` column. Only uid 0 (tailscaled) is
accepted. No row, or any other uid, gets 403, "This door is only for
Tailscale." (`tests` inject the uid through `Config::peer_check`, which
takes the peer's address and our port). A request on `127.0.0.1:13300`
carrying `Tailscale-User-Login` is still this computer's local request, and
the header means nothing there.

If port 13304 is taken by another program when the door turns on, the
problem line is "Port 13304 on this computer is in use by another program,
so other devices can't be let in."; a person's turn-on goes back off, and a
start with `on` retries as below.

What the door serves:

- `GET /health`, `GET /v1/models`, `POST /v1/*` (chat and the other
  OpenAI-compatible routes);
- the Ollama-style routes: `GET /api/tags` and `POST /api/show`;
- `POST /mcp` (the shared tools address, the `other` app's switches).

Nothing else. `/mcp/gimbal` (the assistant's) and every `/mcp/<app>` are
refused with 403: other devices get the one shared address, `/mcp`.

With `found_tools` on (the default), the door's `/mcp` serves every tool
switched on for `other`, including servers found on this computer or added by
hand (`Source::Shared` and `Source::Added`, such as ArtCraft). With it off,
the door's `tools/list` leaves those out and `tools/call` for one gets the
same "Unknown tool" error as a switched-off tool; it may see and call only
Gimbal's own tools (`Source::Own`). A refused found tool through the door
logs `refused=found_tools` on its `tool` line. `127.0.0.1`'s `/mcp` and
`/mcp/<app>` are unchanged either way. Gimbal Manager shows the switch as
**Share tools found on this computer** below the tools address for other
devices, only while **Use from my other devices** is on.

- **Host:** only this computer's own `NAME.TAILNET.ts.net` (from
  `Self.DNSName` in `tailscale status --json`, without the trailing dot),
  with or without `:443`. Anything else gets 403.
- **Origin:** none, or `https://NAME.TAILNET.ts.net` (with or without
  `:443`). Web pages elsewhere are refused with 403, as on `127.0.0.1`.
- **The address guard (AI8):** tools called through the tailnet door never
  open pages on this computer or the home network, even when
  `/etc/gimbal/ai-tools.json` turns **Let tools open pages on this computer
  and home network** on. That switch is for this computer only.

### Who may use it

Tailscale Serve sets `Tailscale-User-Login`, `Tailscale-User-Name` and
`Tailscale-User-Profile-Pic` for a user's own devices, and strips those
headers when a client sends them itself. Tagged devices get none. The
director reads the owner's login once from `tailscale status --json`
(`Self.UserID` → `User[id].LoginName`) when the switch turns on and at each
start, and keeps it in memory only (never in settings or the log).

- **Without the key (the default):** a request is answered only when
  `Tailscale-User-Login` equals that owner account. No header, or another
  account, gets 403: "Only your own devices can use this computer's AI.
  Sign in to Tailscale with the same account on that device."
- **With "Also let others use it with a key" on:** any device in the
  tailnet that sends `Authorization: Bearer <key>` with the right key is
  answered, whatever account it uses, tagged devices included. The owner's
  own devices still get in without a key. A wrong key always gets 403, "The
  key is wrong.", even from the owner's device. Another account without a
  key gets the owner-only line with ", or use the key." added.
- With the key off, another account is refused even if it sends a key.
- The key is 32 random bytes, base64url, with a `gai-` prefix, made by
  Gimbal Manager and kept in the desktop keyring (`application gimbal-ai`
  `key tailnet`). Only its SHA-256 goes to the director (`settings.json`).
  A new key replaces it; turning the door off deletes it from the keyring
  and settings. The director never needs the keyring. The comparison is
  constant time on the 32-byte digest.

### `tailnet.get` and `tailnet.set`

Settings schema 2 gains `"tailnet": {"on": false, "key_sha256": null,
"found_tools": true}`, changed under the settings lock. Client keys are
hashes only.

- **`tailnet.get {}`** → `{"on": bool, "address": "https://NAME.ts.net/v1"
  | null, "key": bool, "problem": "plain words" | null, "found_tools": bool}`.
  `key` is whether a key is set, never the key itself. `problem` is the line
  that stopped the switch from turning on (or the line left when a retry at
  start hasn't worked yet); after a person's `tailnet.set {on: true}` failed,
  turning on failed, so `on` is false. At start with `on` the problem keeps
  `on: true` and the door isn't open.
- **`tailnet.set {"on": bool, "key": "off" | "keep" | <64 hex SHA-256>,
  "found_tools": bool (optional)}`** → the same shape as `tailnet.get`.
  `"off"` removes the key, `"keep"` keeps it, a 64-character lowercase hex
  string replaces it. `found_tools` absent leaves it unchanged. Turning off
  clears the key. Turning on while already on changes only the key and
  `found_tools`; changing `found_tools` alone while on touches neither the
  serve rule nor the key.

Turning on from the person's switch:

1. Checks Tailscale is installed, signed in (`BackendState` Running), the
   CLI works as this user, HTTPS certificates are on (`CertDomains` not
   empty), and reads `Self.DNSName`.
2. Reads `tailscale serve status --json`. If port 443's `/` already points
   at something other than our door, it does not touch it: the problem is
   "Tailscale already shares something else at https://NAME.ts.net/. Turn
   that off first, or ask for help. It shares TARGET." with the target in
   words.
3. Binds `127.0.0.1:13304` (if taken, the problem above), then runs
   `tailscale serve --bg --https=443 http://127.0.0.1:13304` if the rule is
   missing.
4. Saves `tailnet.on`, the key hash and `found_tools` under the lock.

A problem from the person's `tailnet.set {on: true}` switches it back off,
clears the key hash, and returns `on: false` with the `problem` line.

**At director start with `on` (r1):** a problem (Tailscale still starting
or not signed in yet, HTTPS off, a command refused, port 13304 taken, or
something else already on 443 `/`) never changes the saved settings: `on`
and `key_sha256` stay. `tailnet.get` reports `on: true` with the `problem`
line, the door is not open, and the director tries again every 30 seconds,
quietly, until it works or the person turns the switch off. A conflict with
another rule is a problem like the others: it is reported and retried, and
the other rule is never touched. Once an attempt works, the problem clears
and a `settings` event is sent. Turning the switch off while a retry waits
cancels the retry; there is only ever one retry loop, and a second start or
a `tailnet.set` while one runs doesn't start another or bind the listener
twice.

The problem lines, in plain words:

- Tailscale isn't installed: "Install Tailscale from the Store first."
- Not signed in: "Sign in to Tailscale first (Settings → Network →
  Tailscale)."
- HTTPS certificates off: "Turn on HTTPS certificates for your tailnet in
  Tailscale's admin console (DNS page)."
- Port 13304 taken: "Port 13304 on this computer is in use by another
  program, so other devices can't be let in."
- A command refused: "Tailscale said: " followed by Tailscale's own words.

Turning off, or AI going off (D16), stops listening and removes only our
`/` rule (r1): `tailscale serve --https=443 --set-path=/ off` runs only
when 443's `/` still points at our door, so other handlers such as
`/other` are left alone, and the status is read again afterwards. If our
rule is still there, the director logs `tailnet rule_left=yes` and sets
`problem` to "Tailscale didn't remove the rule. Turn it off with: tailscale
serve --https=443 --set-path=/ off". At each director start with `on` it
puts the listener and the rule back if missing (retrying when Tailscale
isn't ready yet, above). At AI-off exit it takes the rule out; the settings
keep `on`, so the next start restores it. Turning the switch off in the UI
also clears the stored key.

### The log

Every tailnet request gets the usual `request` line (client `tailnet`,
route, model, times, status) with `via=tailnet` and either `login=owner`, or
`key=yes` for a key holder. Other people's logins are never written. A
refused request is logged with `via=tailnet` and `refused=<reason>` and no
login; the reasons are `peer`, `off`, `host`, `origin`, `login`, `key`,
and `route`. Tool calls through the door also carry `via=tailnet` and
`login=owner` or `key=yes` on their `tool` line; a found or added tool
refused because `found_tools` is off carries `refused=found_tools`. When
turning the door off leaves our serve rule behind, the `tailnet` line has
`rule_left=yes`.

Connect, Update and Disconnect (Gimbal Manager's `gm-system`) write
`connect` lines: `TIME	event	connect	app=opencode	action=connect
	backup=/path/to/backup` (action `update` or `disconnect`; `-` when no
backup was needed). They never carry a key.

## Recommendations and installs (AI6, AI7)

Local AI's **Recommended for this computer** card and **Install a model…**
(SCOPE-AI.md AI6, AI7, AI-D7, AI-D8). The tier table and the rows are
library code (`recommend.rs`, `hf.rs`); the director reads the computer and
the Hub and runs the downloads (`director/download.rs`).

### The tier table (`crates/gimbal-ai/data/recommendations.json`)

Compiled into `gimbal-ai`; changed only in releases (AI-D7).

```json
{"schema": 1, "date": "2026-12-17", "ram_reserve_mib": 8192, "vram_reserve_mib": 1536,
 "tiers": [{"id": "3", "gpu": true, "vram_min_gb": 6, "ram_min_gb": 0,
            "online_first": false,
            "picks": [{"id": "gemma-4-12b-q4", "title": "Gemma 4 12B", "quant": "4-bit",
                       "vram_min_gb": 8, "repo": "google/gemma-4-12B-it-qat-q4_0-gguf",
                       "revision": "29d0977…", "files": [{"path": "…gguf", "bytes": 6975879296}],
                       "engine": "llama-cpp", "context": 8192, "expect": "…"}]}]}
```

- Every llama.cpp pick names a repo, a **commit** and its exact files, so
  the download is the file that was tested. A Maya pick names Maya's model
  (`maya_model: "qwen4"`) and no files: Maya chooses and fetches its own
  version.
- **Choosing:** the computer's RAM and the graphics cards' memory, each
  rounded to the nearest GB (15.5 counts as 16); a card under 6 GB counts as
  none, built-in graphics that share RAM already do; cards add up. With 6 GB
  or more of cards: the GPU row with the highest card and RAM lines the
  computer meets (a 12 GB card with 12 GB RAM gets tier 3). Otherwise the
  processor row by RAM; without AVX2, the processor rows 1–2 become tier 0
  (`no_avx2`). Tier 3's pick is the first whose `vram_min_gb` the cards
  meet.
- **Notes:** `battery` (running on battery now), `old_table` (the table is
  more than 183 days old), `no_avx2`.

### `recommend`

```json
{"recommendation": {"tier": "3", "pick": {…}, "online_first": false,
   "why": "16 GB of memory and an 8 GB graphics card", "warnings": ["battery"],
   "date": "2026-12-17", "installed": null},
 "computer": {"ram_mib": 16000, "cards": [{"total_mib": 8176, "display": true}],
   "cpu": "…", "cores": 16, "avx2": true, "on_battery": false},
 "hidden": false}
```

`installed` is the model's stable name when Models has the pick (a
llama.cpp pick by its first file's name; a Maya pick by a Maya model with
its name in it). `hidden` is `settings.json`'s `hide_recommendation`, which
`settings.set {"hide_recommendation": true}` changes.

### `hf.repo {text | repo, revision?, fresh?}`

`text` is what was pasted: `https://huggingface.co/owner/name` (with or
without `/tree/<rev>`, `/blob/…`, `/resolve/…`), `hf.co/…` or `owner/name`.
`fresh: true` reads the Hugging Face token from the keyring again (one just
saved). The token (keyring: `service gimbal-ai-tool`, `tool huggingface`,
`name HF_TOKEN`) goes only in the `Authorization` header.

The Hub's own routes (`GIMBAL_AI_HF_URL` overrides `https://huggingface.co`
for tests): `GET /api/models/<repo>[/revision/<rev>]` (`sha`, `gated`),
`GET /api/models/<repo>/tree/<sha>?recursive=true` (followed through its
`Link: …; rel="next"`, at most 50 pages), and for a gated repo one
`GET /<repo>/resolve/<sha>/<file>` with `Range: bytes=0-0` (401 → a sign-in
is needed, or the saved token wasn't accepted; 403 → no access yet).

```json
{"repo": "acme/m-GGUF", "revision": "c0ffee…", "gated": false,
 "access": null,
 "rows": [{"id": "m-Q4_K_M", "kind": "gguf", "quant": "Q4_K_M", "bits": 4,
           "files": [{"path": "m-Q4_K_M-00001-of-00002.gguf", "bytes": …}, …],
           "bytes": 5500000000, "mmproj": true,
           "fit": "gpu", "fit_words": "fits on your graphics card", "blocked": null}],
 "problem": null, "engine_hint": "llama-cpp"}
```

- One row per GGUF quantization; split parts are joined into one row with
  the total size. `mmproj`, MTP, draft (`dflash`) and imatrix files aren't
  rows; one picture reader (F16 when there are several) comes along with
  every row (`mmproj: true`).
- A repo with no GGUF but safetensors: one "Full model" row with its files
  (no `original/`, `.bin`, `.pth`, `.onnx` and the like), `blocked` unless
  vLLM is installed.
- `fit`: the files plus a tenth (at least 512 MB) for an 8K context and the
  engine, against the cards (less 1.5 GB on the display card) → `gpu`;
  against the cards and RAM less 8 GB → `partly`; else `no`. Downloading is
  allowed whatever the fit.
- `access`: `needs_token`, `token_rejected`, `no_access`, or none.
- `problem`: "There's no model called owner/name on Hugging Face, or it's
  private." (the Hub answers 401 for both), or what the repo has instead.

### Downloads

**`models.download {repo, revision, files | all, folder, title?, then?}`** →
`{job, target}` at once. `all: true` (AI9) fetches the whole repo in one
`hf download` with no file named (sherpa-onnx's voice folders are hundreds
of small files): the director lists the files from the Hub's tree first,
for the size, the progress and Cancel; the job has `whole: true`.
`then.speech` (`to_text` or `aloud`, AI9) makes the model found that
switch's model when it's done (`then.voice`: reading aloud's voice);
speech models get no context and no calibration. `folder` is the models folder chosen (AI-D12, a
full path); the files go in `<folder>/<repo name>` (or `<owner>-<repo
name>` when that folder holds something else), with a hidden
`.gimbal-download.json` naming the repo. `folder` joins `settings.json`'s
folders. `then: {"context": N}` sets that context size once the model is
found (a tier's starting size). Fails with `space` when the drive has less
than the rest of the download plus 2 GB, `busy` when the same files are
downloading already.

**`models.download.pause {job}`**, **`.resume {job}`** (also for a failed
one), **`.cancel {job}`** (deletes only the job's files, `hf`'s leftovers
and the folder if nothing else is in it), and **`models.downloads`** → the
jobs:

```json
[{"job": 1, "repo": "…", "revision": "…", "title": "Gemma 4 12B · 4-bit",
  "files": […], "folder": "/home/k/Models", "target": "/home/k/Models/gemma-…",
  "total": 6975879296, "bytes": 2100000000, "speed": 85000000, "eta": 57,
  "file": "gemma-4-12b-it-qat-q4_0.gguf", "state": "running",
  "message": null, "then": {"context": 8192}, "models": [], "xet_off": false}]
```

`state`: `running`, `paused`, `done`, `failed` (`message` in words),
`cancelled`. Finished ones stay listed for a minute.

Events (to `events` subscribers): `models.download.progress` (every
`download_poll`, 1 s), `models.download.paused`, `.done` (with `models`, the
stable names found), `.failed`, `.cancelled`; each carries the job's fields.

**How it runs:** one file at a time, `hf download <repo> <file> --revision
<commit> --local-dir <target>` as the person (`GIMBAL_HF`, set by the Nix
module to huggingface-hub with hf-xet from the system's nixpkgs; else `hf`
on PATH), with `HF_XET_HIGH_PERFORMANCE=1`, `HF_HUB_DISABLE_TELEMETRY=1`,
`HF_HUB_DISABLE_UPDATE_CHECK=1`, `HF_TOKEN` from the keyring when there is
one (never in the arguments), and `HF_ENDPOINT` when the Hub address is a
test's. `hf`'s own messages go to `~/.local/state/gimbal-ai/downloads/<job>.log`.

- **Progress** is the bytes on disk: the file once in place, else the
  largest `.incomplete` copy under `<target>/.cache/huggingface/download`
  written since the run began.
- **huggingface_hub 2.4.0 doesn't continue a half-downloaded file** (step
  0, Dec 17, with Xet and without): Pause keeps finished files, and Resume
  starts the file in progress over. Leftover `.incomplete` copies are
  deleted at the end.
- **A stall** (no growth for `stall_after`, 2 minutes) or a failure stops
  `hf` and runs that file again with `HF_HUB_DISABLE_XET=1` for the rest of
  the job (`download-retry`); a second one fails the job ("The download
  stopped making progress. Try again later.", or `hf`'s reason in words).
- **Done:** the director scans, finds the models in `<target>`, sets
  `then.context`, and starts a quick calibration with `apply: true` for each
  (vLLM's and Strata's say `not_offered`, which is ignored).
- **Restarts:** unfinished jobs are kept in
  `~/.local/state/gimbal-ai/downloads.json` and come back as `paused`;
  nothing resumes by itself. Stopping the director pauses the running ones.

### Maya's setup as a download (AI7b)

Maya fetches and prepares its own models, so a Maya tier's Install runs
Maya's own setup as a job of its own kind.

**`models.download.maya {folder, model, title?, then?}`** → `{job, unit}`.
`model` is Maya's `--model` name (`qwen4`; letters, digits, `._/-`),
`folder` Maya's models folder (a full path; not added to `settings.json`'s
folders: Maya's adapter lists its models). Before it starts:

- `gimbal-maya status --json` must list `"setup-yes"` in `features`
  (gimbal-nix HANDOFF-25); else **409 `old`**, and Gimbal Manager opens
  Maya's setup in a terminal as before;
- Maya mustn't be running (its setup rebuilds the engine a running Maya
  uses; Gimbal never stops Maya by itself): **409 `maya-running`**;
- `gimbal-maya check --models DIR` must pass: else 400 with its reason;
- one Maya job at a time: **409 `busy`**.

**How it runs:** `systemd-run --user --collect --unit
gimbal-ai-setup-maya-<job> --slice background.slice /bin/sh -c …` runs
`gimbal-maya setup --models DIR --model NAME --yes` (Maya's suggested
answers, the download without asking, no terminal), stdout to
`~/.local/state/gimbal-ai/downloads/maya-<job>.log`, stderr to `.err`, the
exit code to `.rc` once it ends. The unit isn't bound to the director:
**restarting gimbal-ai doesn't stop it**, `stop_all` leaves it, and a
restarted director follows a `running` Maya job again.

The director reads the log every `download_poll`: Maya's newest whole line
is `message`; a line in Maya's download form (`12.3 / 30.1 GB (41%) · …`)
also sets `bytes` and `total`, any other line sets both to 0 (Gimbal
Manager's bar then pulses). The job's extra fields:

```json
{"job": 7, "kind": "maya", "maya_model": "qwen4", "unit": "gimbal-ai-setup-maya-7",
 "exit": null, "repo": "maya:qwen4", "files": [], "total": 0, "bytes": 0,
 "state": "running", "message": "=== Step 4: the engine ===", …}
```

Jobs saved before AI7b have no `kind`: they're `"hf"`.

**How it ends** (`exit`, gimbal-maya's code): 0 → the director scans,
takes the first Maya model whose name has `maya_model`, sets
`then.context` and starts a quick calibration (`done`, `models`); 3 →
`failed`, "Maya finished without setting up a model. Try again, or open
Maya's setup."; 5 → `failed`, "Maya's setup is already running (perhaps in
a terminal). Try again when it's done."; anything else → `failed` with
Maya's last line ("Maya's setup stopped: …"; gimbal-maya's own
"gimbal-maya: …" lines lose that prefix). The unit gone without an exit
code → `failed`, "Maya's setup stopped unexpectedly. Try again."

**Pause** stops the unit (`paused`); **Resume** (from `paused` or
`failed`) runs the same setup in a new unit (Maya skips finished files;
the earlier log is kept as `.log.1`). **Cancel** stops it and **deletes
nothing** (`cancelled`): which files are whose is Maya's to say (Remove's
Files no model uses, AI8e).

**The log:** `download-started` (job, repo, revision, files, folder),
`download-retry` (job, file, why), `download-done` (job, repo, revision,
models), `download-failed` (job, reason), `download-cancelled` (job, repo).
Never a token.

**The command:** `gimbal-ai recommend [--json]`, `gimbal-ai downloads
[--json]`.

## Speech (AI9)

Two switches in Local AI → Speech (SCOPE-AI.md AI-D24), both off: nothing
runs and nothing answers until one is on. Built in AI9
(`gimbal-manager-prompts/AI9-speech.md`); the code is
`crates/gimbal-ai/src/speech.rs` (arguments, OpenAI's fields, WAV) and
`src/director/speech.rs` (the runtime).

### Routes

On the chat address, with its Host/Origin rules and 64 MiB limit, and
through the tailnet door:

- **`POST /v1/audio/transcriptions`**: OpenAI's multipart form. The director
  doesn't read it: it goes to `whisper-server` byte for byte. `model` is
  ignored (one speech-to-text model). `json` answers are tidied to OpenAI's
  shape (whisper-server puts a leading space and a line break between
  segments); `text` comes back as `text/plain`; `srt`, `vtt` and
  `verbose_json` as whisper-server writes them. whisper-server's CORS header
  isn't passed on.
- **`POST /v1/audio/speech`**: OpenAI's JSON. `input` (at most 4,096
  characters), `voice` (a Kokoro voice name picks it; OpenAI's names and
  anything unknown get the saved voice, else `af_heart`), `speed` 0.25–4
  (Kokoro's and Piper's length scale `1 / speed`), `response_format` (`mp3`
  out of the box, `opus`, `aac`, `flac`, `wav`, `pcm`). `model` is ignored.
  The whole file comes back with OpenAI's Content-Type. `wav` is sherpa-onnx's
  own (16-bit mono; Kokoro 24 kHz, Piper 22.05 kHz); `pcm` is raw 16-bit
  little-endian at 24 kHz (Piper's resampled); the rest through ffmpeg
  (`GIMBAL_FFMPEG`, else `ffmpeg` on PATH; none: 400).
- **`POST /v1/audio/translations`**: 404, "Translating speech isn't offered
  yet."

| Code | Status | When |
| --- | --- | --- |
| `speech_off` | 409 | "Speech to text is off. Turn it on in Gimbal Manager → AI → Local AI → Speech." (or "Reading aloud …") |
| `speech_not_ready` | 409 | its program isn't installed; no model yet (or the download's progress); the model is missing or on a drive that isn't connected |
| `bad` | 400 | the recording can't be read ("FFmpeg conversion failed."), no `file` field, no `input`, too long, speed or format out of range, ffmpeg missing for mp3/opus/aac/flac |
| `memory` | 507 | Whisper fits on no card and not in RAM |
| `engine` | 502 | whisper.cpp or sherpa-onnx failed, with its last line |
| `busy` | 503 | more than 8 waiting to be read aloud |

### Speech to text: `whisper-server`

- Started on the first request as the transient unit
  `gimbal-ai-speech-to-text` (`systemd-run --user --collect`, bound to the
  director's unit, `background.slice` when slow-when-busy is on, a port from
  13310–13399): `whisper-server -m MODEL --host 127.0.0.1 --port PORT
  --inference-path /v1/audio/transcriptions --convert --tmp-dir
  $XDG_RUNTIME_DIR/gimbal-ai/speech -l auto -t THREADS` (cores less two,
  2–16). Ready when `GET /health` answers 200.
- **Where:** the card with the most free memory that doesn't drive the
  screens (1 GB kept), else the screens' card (the reserve kept): with
  `DRI_PRIME=pci-0000_11_00_0` (Mesa puts that card first) and `-dev 0`.
  Else the processor (`-ng`) when RAM has the need plus 2 GB. The need:
  its last start's, else the file plus a fifth plus 256 MiB (step 0:
  large-v3-turbo used 1,818 MiB on a card).
- **Beside others, always:** a transcription never unloads the chat model,
  and a chat load never stops Whisper (it counts through the free memory it
  reads).
- **Stops** (`speech-stop`, `why`): `idle` after `idle_unload_min` minutes,
  or 10 when that isn't set (0: never); `off` when its switch goes off;
  `model` when its switch's model changes; `stopping` with the director;
  `stopped` when its unit died. Never while it answers. One request at a
  time is whisper-server's own.

### Reading aloud: `sherpa-onnx-offline-tts`

sherpa-onnx has no speech server, so each request runs the command in its
own unit (`systemd-run --user --collect --wait --pipe`, `gimbal-ai-read-aloud-N`,
`RuntimeMaxSec=600`), writing a WAV under `$XDG_RUNTIME_DIR/gimbal-ai/speech`
that's read and deleted. Its start costs about a second (step 0); nothing
runs between requests. One at a time; at most 8 waiting.

- Kokoro (a folder with `voices.bin`, `tokens.txt` and an `.onnx`):
  `--kokoro-model --kokoro-voices --kokoro-tokens --kokoro-data-dir
  (espeak-ng-data)`, the English lexicon for `a…`/`b…` voices plus the
  Chinese one when present, else `--kokoro-lang` from the voice's first
  letter (`e` es, `f` fr, `h` hi, `i` it, `j` ja, `p` pt-br),
  `--kokoro-length-scale`, `--sid` (the voice's place in the model's own
  `speaker_names` metadata), `--num-threads` (cores, 2–8),
  `--output-filename`, then `--` and the text (text starting with `--` would
  be read as an option).
- Piper (`X.onnx`, `X.onnx.json`, `tokens.txt`): `--vits-model --vits-tokens
  --vits-data-dir --vits-length-scale`, the rest the same.

### Which models

Speech models are found by their files on every models folder (scan.rs):
Whisper is `ggml-*.bin` starting with ggml's magic (`lmgg`), named
`whisper-<size>` (`-q5` for its bits); Kokoro and Piper are folders, named
after the folder. Their `format` is `whisper`, `kokoro` or `piper`.

`recommend` also answers `speech: {to_text, aloud}`: the first of the tier
table's `speech` picks this computer meets (`needs_card`, `needs_avx2`,
`cores_min`):

| Switch | Computer | Pick |
| --- | --- | --- |
| Speech to text | a graphics card of its own | `ggml-large-v3-turbo.bin`, 1.6 GB |
| | AVX2 and 8 cores or more | `ggml-large-v3-turbo-q5_0.bin`, 574 MB |
| | anything else | `ggml-base.bin`, 148 MB |
| Read aloud | AVX2 and 4 cores or more | `csukuangfj/kokoro-multi-lang-v1_0` (whole repo, 401 MB), `af_heart` |
| | anything else | `csukuangfj/vits-piper-en_US-lessac-medium` (whole repo, 81 MB) |

### Status, events and the log

`status.speech`: `{to_text, aloud}`, each `{on, ready, model, running,
device, voice, why}` (`device`: a card's PCI address or `processor`; `why`:
the not-ready reason in words). A `speech` event (with the same `speech`)
goes out when Whisper starts or stops and when the switches change.
`gimbal-ai status` prints a line for each switch that's on.

Log kinds: `speech-start` (`model`, `device`, `seconds`), `speech-stop`
(`model`, `why`), `speech-request` (`route`, `status`, `ms`, and `bytes` of
the recording or `chars` of the text), `speech-failed` (`reason`). Never
the words, the text or the audio. Leftover speech units from a crash are
stopped at start (`leftover-stopped`).

