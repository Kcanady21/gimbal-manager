# The director: `gimbal-ai`

Gimbal's local AI director gives every local model on the computer **one
address**, loads the right model on the right engine when a client asks for
it, keeps **one big model loaded at a time**, and never stops an answer in
progress. It is a standalone program with no GTK (crate `crates/gimbal-ai`,
binary `gimbal-ai`); Gimbal Manager is one of its clients. This document is
its contract: keep it current with the code.

Plan: `gimbal-manager-prompts/SCOPE-AI.md` (AI-D3, AI-D4, AI-D11, AI-D13,
AI-D14, AI-D15). Built in AI4 (`AI4-the-director.md`).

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
engine's set size (Maya's config, Ollama's `num_ctx`), else its trained
maximum capped at what the memory estimate says fits (AI-D14), else 8K.
Ollama's and Strata's sizes are their own ("Context set in Ollama"):
Ollama's `/v1` reloads a model at Ollama's own size, whatever it was loaded
with (checked Dec 13, Ollama 0.40.17).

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
  "settings": {"always_load": false, "beside_others": false}, "aliases": []}]
```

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
| `lagged` | `missed` (the reader fell behind) |

**`calibrate`** → fails: "Calibration comes in a later version." (reserved
for AI4b).

### The command

`gimbal-ai status | models | load NAME [--anyway] | unload [NAME] | rescan`
talk to the running director through the socket and print plain words, or
JSON with `--json`. Exit 3: Local AI isn't running.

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
 "models": {"qwen2.5-0.5b-instruct-q4": {"context": 16384, "always_load": true, "beside_others": true}},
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
| Ollama | `POST /api/generate {"model", "keep_alive": -1}` | `keep_alive: 0` | the director's own count | Ollama's own |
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
`idle-unload`, `leftover-stopped`. Never message text. AI2's removal lines
(`TIME\tremoved\t…`) share the file.
