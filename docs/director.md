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
`vllm`, `ollama`, `lms`, `gimbal-maya`), `systemd-run`/`systemctl --user`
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
| `loading` | `model` |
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
 "slow_when_busy": false}
```

- `idle_unload_min`: missing = this computer's default (off on desktops; on
  a laptop, 15 minutes while on battery); 0 = never.
- `slow_when_busy` (AI-D15): engines the director starts run in
  `background.slice` (from their next start; on Gimbal OS that slice has
  `CPUWeight=30` and no IO weight of its own); for Maya, its unit gets
  `CPUWeight=30 IOWeight=30` at runtime (`systemctl --user set-property
  --runtime`), else 100. Graphics-card priority isn't touched (HANDOFF-19).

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
