# AI4: the director (`gimbal-ai`)

Brief: `gimbal-manager-prompts/AI4-the-director.md` (Kyle: brief attached
with `/gimbal-os`, Dec 13). Built Dec 13 on top of 0.51.0 (`64c4c59`).
Commit locally in both repos; Kyle pushes. The version is the next free one
at release (0.52.0).

The contract is `docs/director.md`.

**Released Dec 13, 2026 as 0.52.0** (Kyle: "Release AI4"): tag `v0.52.0` at
`7425cbe` ("Release 0.52.0" on `18ab293`, Maya live, and `e990736`, AI4).
check.sh on the release commit: all checks passed, 934 tests (the
search-scroll flake didn't show up). gimbal-nix main=stable=`bf35cb6` (input
bump, CHANGELOG 0.52.0 and "Gimbal OS f921da6." under 0.51.0, on AI4 Part B
`70b7b36`); Kyle's system built with `gimbal-manager-0.52.0`, the
`gimbal-ai` user unit in `default.target.wants` and Part B's `gimbal-maya`;
cache gimbal-cache `7ab4d5f` (14 paths, verified).

## What was built

**Part A, Gimbal Manager**

- `crates/gimbal-ai` gains the running director behind a `director` cargo
  feature (default on for the crate, off for Gimbal Manager, which uses the
  library and the client only):
  - `director/mod.rs`: the state, the swap queue (doors close, waits for
    answers in progress up to 120 s, one big model at a time, "beside
    others", idle unload with a test clock), loads and unloads through the
    adapters on blocking threads, the memory check, what each load used
    (`measured.json`), noticing models loaded outside it every 5 s, AI off
    → unload → exit, SIGTERM → the same, leftover engine units stopped at
    start, `settings.set` checked;
  - `director/http.rs`: hyper 1.x on `127.0.0.1:13300`: `/v1/models`,
    `POST /v1/*` forwarded with only the model's bytes swapped (`rewrite.rs`),
    `/api/tags`, `/api/show`, `/health`; Host and Origin checks, 64 MiB cap,
    SSE `: loading NAME` comments while a streaming request waits, one error
    event after a failed load, a hang-up leaves the queue or closes the
    engine's connection; one log line per request;
  - `director/control.rs`: the socket (folder 0700, socket 0600),
    line-delimited JSON v1: hello, status, models, engines, load, unload,
    rescan, settings.get/set, events, calibrate (reserved);
  - `protocol.rs` (the shared types), `client.rs` (blocking, std
    `UnixStream`), `names.rs` (stable names in `names.json`, aliases),
    `memory.rs` (free RAM/VRAM from /proc and sysfs, NVIDIA through
    nvidia-smi, the display card by connector, ROCm's device order from the
    KFD topology, the battery, the GGUF estimate, the sentence), `log.rs`
    (the `event` lines, rotation at 5 MB), settings schema 2 with
    `settings::update` under an `flock`;
  - the adapters' new methods (load, unload_loaded, loaded, idle, estimate,
    footprint, context_fixed) for llama.cpp, vLLM, Maya, Ollama, LM Studio,
    Strata;
  - `gguf.rs` reads `block_count`, `embedding_length`, `head_count`,
    `head_count_kv`, `key_length`, `value_length` (still never past the
    key–value section);
  - `src/main.rs`: `gimbal-ai serve | status | models | load | unload |
    rescan`, `--json`.
- Server stack as the brief proposed: **tokio 1.54.2 + hyper 1.13.1**,
  hyper-util 0.1.22, http-body-util 0.1.5, bytes 1.12.2 (all MIT), pinned
  with `=`, only in gimbal-ai. No reason against them turned up.
- Gimbal Manager (`local_ai_director.rs`, wired into `local_ai_page.rs` and
  `ai_tab.rs`): the status group, the opened row's Load now / Unload, Set as
  default, Context size (presets up to the trained maximum, "About X GB at
  this size; up to Y fits (estimate)."), Always load this model, May stay
  loaded beside others, the stable name with Copy; Advanced (Unload after
  idle, Keep free for the screens, Let local AI slow down when the computer
  is busy, the address with Copy); the memory dialog with Load anyway; the
  marker and the unit; events on a thread into an `async-channel`; Remove on
  a loaded model unloads it through the director first. Search: "default
  model", "context size", "unload" → Local AI.
- Packaging: `-p gimbal-ai` in the flake's build, and `nix/gimbal-ai.nix`
  (the user unit), exported in `nixosModules.default` beside gimbald's (and
  on its own as `nixosModules.gimbal-ai`). That's how gimbald is wired
  today: a module in this repo that gimbal-nix imports.

**Part B, gimbal-nix**

- `flake.nix`: `services.gimbal-ai.enable = !config.gimbal.live`, only when
  the gimbal-manager input exports `nixosModules.gimbal-ai` (so main keeps
  evaluating, unchanged, against v0.51.0 until the release moves the input).
  A guard on `options.services ? gimbal-ai` inside the module was tried
  first: infinite recursion.
- `gimbal-maya start NAME`: the bridge's new `select` does what Maya's own
  switch does with Maya stopped (its `missing()` refusal, `own_defaults()`,
  the config made the newest, which `maya.py` starts without `--config`),
  then the user service starts. Running with another model: refused (the
  director switches a running Maya through Maya's own API instead).
- `gimbal-maya stop --when-idle [--wait S]`: `wait_idle` (as `delete`),
  exit 4 with the reason when Maya is still answering. Plain `stop` as
  before; unknown options are refused now.
- `checks/maya-recipe.nix` section 6 for both.

## Step 0 (Dec 13)

1. **Maya, v1.2.11 installed** (`~/.local/share/gimbal-maya/project-maya`,
   tag `v1.2.11`, one config `maya-qwen4-fitq-4.0bpw.json`, port 8080, no
   API key):
   - `GET /status` (`busy`, `queued`, `tokens_per_s` while answering),
     `GET /v1/models` (one entry with `context_length` and `meta.n_ctx`),
     `GET /api/context` (`context`, `min`/`max`, `kv_gb`, `kv_ram_gb`,
     `vram_gb`, `reload`, `load_s`) as the brief says. Two differences from
     the brief: the switch is `POST /api/models/switch {"file":
     "maya-NAME.json"}` (not `{"name": …}`), and a context change is `POST
     /api/context {"max_context": N}` (202; it reloads after the request in
     flight, puts the old size back if the new one fails, and saves a good
     one into the config). Maya also has Ollama-style `/api/ps`, `/api/tags`.
     Its settings routes want `Content-Type: application/json` and no
     foreign `Origin`; the director's requests pass.
   - `gimbal-maya serve` runs `maya --plain`, which is `maya.py`'s start:
     it sets `MAYA_RESTART_ON_UPDATE=1` for the server it starts
     (`maya.py:8017`), so a switch makes Maya start itself again on the new
     config after the request in flight. The director uses the switch when
     Maya runs, and `gimbal-maya start NAME` when it doesn't.
   - **No estimate before a load.** `serve/models.py` has family-specific
     fits (GLM's, IK2's, Hy4's) but nothing that says what any config needs.
     So the director uses what Maya's last load at that context used
     (free memory before less after, in `measured.json`); the first time,
     the check says "The engine checks its own memory" and doesn't block.
   - A client hanging up: Maya catches it (`GeneratorExit` →
     `finish = "disconnect"`, and `cancel.set()` stops the engine,
     `server.py:6021`, `8100`).
2. **Ollama 0.40.17** (scratch `ollama serve` on 127.0.0.1:11500 from
   `nix-shell -p ollama`, `OLLAMA_MODELS=/tmp/gimbal-ai4-ollama/models`, the
   0.5B GGUF imported as `tiny`): loaded with `/api/generate
   {"keep_alive": -1, "options": {"num_ctx": 8192}}`, `/api/ps` said
   `context_length: 8192` and `expires_at` year 2319. One `/v1/chat/
   completions` request later: `context_length: 4096`, `expires_at` five
   minutes on. **`/v1` reloads the model at Ollama's own size and resets its
   keep-alive.** So Ollama's rows say "Context set in Ollama" with Context
   size read-only, and the director loads Ollama models with `keep_alive:
   -1` and no `num_ctx`. No translation layer.
3. **The display card and llama.cpp's devices.** DRM: `card1` has the
   connected connectors (DP-2, DP-3) and is `0000:03:00.0`; `card0` is
   `0000:11:00.0`; `card2` is the integrated Radeon 610M (`0000:79:00.0`,
   2 GiB). `llama-server --list-devices` (llama-cpp-rocm 1.0.0, build
   12359) prints `ROCm0`, `ROCm1` (both "RX 7900 XT", no PCI address) and
   `ROCm2` (the integrated card). The KFD topology's GPU nodes, in node
   order, are 1 = `03:00.0`, 2 = `11:00.0`, 3 = `79:00.0`, and ROCm numbers
   its devices in that order: **ROCm0 = 03:00.0 = the card that drives the
   screens today.** `--fit-target` takes one MiB value per device in that
   order (a single value is broadcast), so the director writes
   `3584,1024,1024`; it reads the order and the display card each load,
   nothing is hard-coded. Confirmed live below (the reserve landed on
   03:00.0).
4. **LM Studio** (from its documentation; not installed): `lms server
   start`, `lms load KEY --context-length N --identifier NAME -y` (KEY: the
   model's folder under LM Studio's models folder), `lms unload NAME`, `lms
   ps --json`. Fixture tests only.

## What each adapter calls

| Engine (version seen) | Load | Unload | Loaded / idle |
| --- | --- | --- | --- |
| llama.cpp (llama-cpp-rocm 1.0.0, b12359) | `systemd-run --user --collect --quiet --unit gimbal-ai-llama-cpp-NAME [-p BindsTo=gimbal-ai.service -p After=gimbal-ai.service] [--slice background.slice] llama-server -m MAIN [--mmproj P] -c CTX --host 127.0.0.1 --port PORT --alias NAME --no-webui --fit on --fit-target LIST`, ready on `/health` 200 | `systemctl --user stop UNIT` | its units (`list-units gimbal-ai-llama-cpp-*`); `/slots` `is_processing` |
| Project Maya (1.2.11) | `gimbal-maya start NAME`, or `POST /api/models/switch {"file"}`; ready when `/api/models` runs it and `/health` is ok; `POST /api/context {"max_context"}` when it differs; AI-D15: `systemctl --user set-property --runtime gimbal-maya.service CPUWeight=30 IOWeight=30` (else 100) | `gimbal-maya stop --when-idle` (exit 4 = still answering) | `/api/models` `running`; `/status` |
| Ollama (0.40.17 in step 0) | `POST /api/generate {"model", "keep_alive": -1}` | `keep_alive: 0` (AI2) | `/api/ps` (also its `size` as the footprint) |
| LM Studio (docs) | `lms server start` if needed, `lms load KEY --context-length CTX --identifier NAME -y` | `lms unload NAME` | `lms ps --json` |
| vLLM (fixtures) | `systemd-run … vllm serve PATH --host 127.0.0.1 --port PORT --max-model-len CTX --served-model-name NAME`, `/health` | stop the unit | its units |
| Strata (0.2.30, no models) | forwarded only when its `/v1/models` lists the model, else 409 | none | `/v1/models` |

An older `gimbal-maya` (before Part B) ignores arguments it doesn't know:
its `stop --when-idle` would stop Maya at once and `start NAME` would start
the newest config. So the adapter asks `gimbal-maya help` first: without
`start [NAME]` it says "Needs a Gimbal OS update"; without `--when-idle` it
waits for Maya's own `/status` idle itself, then runs plain `stop`.

## The live run (Dec 13, Kyle's desktop)

The director ran by hand from the build (`gimbal-ai serve`, release build at
the end), on port 13300, with scratch `XDG_CONFIG_HOME`, `XDG_STATE_HOME`,
`XDG_DATA_HOME`, `XDG_CACHE_HOME` under `/tmp/gimbal-ai4-live` (AI on in a
scratch `agents.json`, `/tmp/gimbal-ai4-models` the only models folder),
`llama-server` from `nix-shell -p llama-cpp-rocm` (1.0.0, b12359). Never as
Kyle's unit (it isn't installed yet). Two small GGUFs, downloaded into
`/tmp/gimbal-ai4-models` and deleted afterwards: Qwen2.5 0.5B Instruct
Q4_K_M (491 MB) and Qwen2.5 1.5B Instruct Q4_K_M (1.1 GB).

**One deviation:** `XDG_RUNTIME_DIR` stayed `/run/user/1000`.
`systemd-run --user` and `systemctl --user` find the user manager through
it (a scratch one failed with "Failed to connect to user scope bus", which
the first request reported as a plain error event, as designed). So the
director's socket was `/run/user/1000/gimbal-ai/control.sock` during the run;
the folder is gone again.

- **`/v1/models`:** both models as `qwen2.5-0.5b-instruct-q4` and
  `qwen2.5-1.5b-instruct-q4`, `owned_by: llama-cpp`, `context_length` and
  `meta.n_ctx` 32768 (the trained maximum; everything fits).
- **A streamed answer from each:** 0.5B: `: loading qwen2.5-0.5b-instruct-q4`
  first, then the chunks; load 1.6 s, first token 2.5 s after the request.
  1.5B: load 1.1 s.
- **A swap while a long answer streams:** a 600-token answer from the 0.5B
  (2.3 s) with a request for the 1.5B 1 s in: the long answer finished
  whole (602 chunks and `[DONE]`), then unload 0.1 s, load 1.1 s; the
  waiting request was answered 3.2 s after it arrived (log: `waited_ms=3245`).
  Again with a 6,000-token answer (`ignore_eos`, passed through untouched):
  the waiting request waited 26.9 s, every token of the long answer arrived,
  nothing cancelled. Last swap shown: 1–2 s.
- **A client that hangs up mid-answer:** `curl --max-time 1.5` on a
  4,000-token answer (337 chunks read): `llama-server`'s journal says
  `srv stop: cancel task` at 374 tokens, every `/slots` entry
  `is_processing: false` half a second later; the log line has
  `total_ms=1500 status=200`.
- **`gimbal-ai status`:** "Loaded: qwen2.5-1.5b-instruct-q4 · llama-cpp ·
  32K context · uses about 3.2 GB", "Last swap: 2 s", RAM 116 GB free, both
  cards with free/total, `(screens)` on 03:00.0.
- **The reserve on the display card:** the unit's command line has
  `--fit-target 3584,1024,1024` (ROCm0, ROCm1, the integrated card). To
  prove ROCm0 is 03:00.0, one load with the reserve at 19,800 MiB: 03:00.0
  grew by only 200 MiB and 11:00.0 took 2.4 GB (with 3,584: about 1.4 GB on
  each). **Found:** ROCm doesn't count other programs' use: `--list-devices`
  said ROCm0 had 20,378 MiB free while sysfs said the desktop used 1.2 GB
  of it, so a 3.5 GB margin would have left only about 2.4 GB really free.
  **Fixed:** each card's fit target now adds what's in use on it already
  (sysfs), e.g. `--fit-target 4793,1050,1043`.
- **The memory check:** a header-only test file claiming 2,000 layers
  ("Huge Test", 1 KB): `gimbal-ai load` and the endpoint both refuse it,
  HTTP **507**: "huge-test-q4 may not fit. Needs about 550 GB; 155 GB is
  free (RAM 116 GB, graphics cards 36 GB), keeping 3.5 GB for the screens.
  Load it from Gimbal Manager → AI → Local AI to load it anyway." In Gimbal
  Manager its Load now opened the memory dialog; **cancelled** (there's no
  model behind it); the log has no load of it.
- **Gimbal Manager's status group live** (private Broadway display, private
  D-Bus, the same scratch folders, `llama-server` on its PATH): loaded,
  memory per card, last swap, Unload; "1 waiting for
  qwen2.5-0.5b-instruct-q4" during a swap; the opened row; Advanced. Keep
  free for the screens + → 4.0: the director's settings and the file both
  said 4096 MiB.
- Afterwards: every process stopped by PID, no `gimbal-ai-*` unit, nothing
  listening on 13300, 13310–13399 or 11500.

Found and fixed during the run, besides the reserve:
- `models` took 1.6 s: the GGUF reader skipped each vocabulary word with a
  seek, and a seek through `BufReader` throws its buffer away (150,000
  words = 150,000 system calls, several headers per model). Short skips
  now read through the buffer: 18 ms. Local AI's scans read these headers
  too.
- The loaded model's row had no "Loaded" mark when the director loaded it
  (the library's scan doesn't know llama.cpp units): it now uses the
  director's answer too (UI test added).
- "Let local AI slow down…" said "the processor and the drive", but
  `background.slice` on Gimbal OS has `CPUWeight=30` and no IO weight: it
  now says "the processor".

## T8: AI-D15's cost

Tokens per second, llama.cpp's own `predicted_per_second`, 300-token
answers from the 1.5B model through the director (`temperature: 0`). The
load: a clean `cargo build --workspace --release` of this repo into a
scratch target folder (48–49 s on 24 threads, load average up to ~9.7),
answers measured back to back for its whole length.

| Let local AI slow down… | Nothing else running | During the build (34 answers each) |
| --- | --- | --- |
| Off (`app.slice`) | 227.2, 227.4, 228.5 | mean 218.5, min 182.3, max 229.9 |
| On (`background.slice`, CPUWeight=30) | 227.9, 227.3, 228.5 | mean 215.9, min 152.9, max 228.0 |

- With nothing else running: **no difference** (within run-to-run noise).
- During the build: on costs about **1% on average** and its worst moment
  was deeper (153 vs 182 tok/s). The build took the same time either way
  (48.85 vs 48.87 s): on this machine a build barely slows a small model
  that runs on the graphics cards, so there's little for the switch to
  give back. A model that leans on the processor (one split into RAM) is
  where it would matter; not measured here.

## Project Maya live

**Run live Dec 13, on Kyle's yes** ("Yes, run Maya live"), with nothing else
using Maya: `gimbal-maya.service` inactive, nothing on 8080 or 13300, 116 GB
RAM free, both cards idle. The director (release build) ran by hand with
scratch `XDG_CONFIG_HOME`/`XDG_STATE_HOME`/`XDG_CACHE_HOME`, Kyle's real data
folder (where Maya's clone is) and runtime folder, and **Part B's
`gimbal-maya`** first on its PATH (`gimbal-maya-2` from the system built
above; the installed one is v1.2.11's, without `start NAME`). Maya v1.2.11,
config `maya-qwen4-fitq-4.0bpw` (FITQ 4.0 bpw, 1M context, port 8080).

- `/v1/models` listed it as **`qwen4-35b-a3b-q4`**, `owned_by: maya`,
  `context_length` 1,048,576, beside the 0.5B GGUF.
- **Load through `/v1/chat/completions`** (streamed, Maya stopped):
  `gimbal-maya start maya-qwen4-fitq-4.0bpw` (gimbal-maya's log: "chose
  maya-qwen4-fitq-4.0bpw to start"), then the service. Load 7.2 s (its files
  were in the page cache), 5 `: loading` comments, first token 9.0 s after
  the request, the answer in plain words. The first load's check said "The
  engine checks its own memory"; the director measured **37,281 MiB** (free
  memory before less after) into `measured.json`. Status: "Loaded:
  qwen4-35b-a3b-q4 · maya · 1M context · uses about 36 GB".
- **A swap to the 0.5B GGUF:** Maya idle by `/status`, then `gimbal-maya stop
  --when-idle`: 0.7 s, 37.4 GB back; the 0.5B loaded in 1.0 s; answered 2.0 s
  after the request. `gimbal-maya.service` inactive, 8080 closed.
- **And back:** the 0.5B unloaded in 0.1 s; the memory check now used
  Maya's measured 36 GB (`checked=true`); Maya up again in 6.1 s; answered
  8.7 s after the request.
- **Unload** through `gimbal-ai unload`: Maya stopped once idle, 0.7 s.
- **Found:** with Maya loaded, the screens' card had **3.1 GB free**, under
  the 3.5 GB reserve. Maya places its own layers from its config (the
  director's check counts the total only, and Maya's `--reserve-gb` is
  Maya's setting). For Kyle to decide: leave it to Maya's config, or have
  the director refuse/warn when an engine it can't place leaves the screens'
  card under the reserve (AI4b's calibration could measure it).
- The director set `CPUWeight=100 IOWeight=100` on `gimbal-maya.service` at
  runtime (AI-D15 off); those two runtime drop-ins were removed afterwards
  and the user manager reloaded: no drop-ins, unit inactive, as before.
- Also found: `gimbal-ai status | head -1` panicked on the closed pipe;
  fixed (the command ends quietly).

## The check

`scripts/check.sh` (in the skill's rust-gtk shell, rustup 1.95.0): fmt,
clippy `-D warnings`, the tests (`headless.sh: private headless Mango`; no
`gtk4-broadwayd` left), the release build, `cargo deny check` (advisories,
bans, licenses, sources ok with tokio, hyper, hyper-util, http-body-util and
bytes): **all checks passed, 934 tests, 0 failed** (gimbal-ai 77, gm-ui
250). The search-scroll flake didn't show up.

New tests: names (stable across scans, clashes, aliases), settings (schema
1 → 2, two writers under the lock), the GGUF attention numbers and the cache
per token, memory (fixture `/proc/meminfo` and sysfs: the display card by
connector, the integrated card left out, ROCm's order from KFD, the battery,
the estimate, the sentence), the request rewrite (byte for byte), the log
(rotation), each adapter's director calls against recorded answers (the
exact `systemd-run` + `llama-server` and `vllm serve` lines, Maya's start,
switch, context and `stop --when-idle`, Ollama's keep-alive load, LM Studio's
`lms load`), a load that dies (the journal's lines), and the director against
a fake engine: routing (default, unknown, offline, `/v1/models`, `/health`,
`/api/tags`, `/api/show`), Host/Origin/no CORS/the body cap, two clients at
once, a swap that waits with the doors closed (order and the log checked,
never the request's text), a waiting client that hangs up, a streaming
client that hangs up (the engine sees it), beside others, idle unload with a
moved clock, keep-alive comments and the error event, a load that dies,
507 / `memory` / Load anyway / Always load, the socket (0600/0700, every
method, a bad version, settings checked, events in order), AI off at start,
AI turned off while running, the fit targets. UI (fake director on a scratch
socket): the status group (loaded, loading + waiting, not running → Start
and the journal), the opened row (Load now → the memory dialog → Load
anyway, Set as default, Context size and its line and presets, both
switches, the stable name, Maya's line, Loaded through the director),
Advanced (through the director, and into the file when it isn't running),
AI off (no connection, no status, `stop` asked, the marker gone), search.

gimbal-nix: `nix build .#checks.x86_64-linux.maya-recipe` passed (section 6
is new).

Nix: this repo's `nix build .#default` ships `bin/gimbal-ai`. Kyle's whole
system (`/etc/nixos#…toplevel`, a full build, not a dry run) built with
gimbal-nix main at `70b7b36` and its gimbal-manager input pointed at this
commit: `nixos-system-kyle-desktop-…` (`b5nf5s1s…`), with
`etc/systemd/user/gimbal-ai.service` (`ExecStart=…/bin/gimbal-ai serve`,
`ConditionPathExists=%h/.config/gimbal-ai/run`, `TimeoutStopSec=150`,
`KillMode=mixed`) in `default.target.wants`. With the input still at
v0.51.0, gimbal-nix evaluates with no `gimbal-ai` unit (the guard). Not
switched.

## Screenshots (`AI4-the-director/`)

From the private Broadway display during the live run, saved by a headless
chromium on the same display:

- `status-loaded.png`: the status group with the 0.5B loaded (llama.cpp,
  32K, about 2 GB), memory per card and RAM, the last swap; the row's
  Loaded mark.
- `status-waiting.png`: during a swap: "1 waiting for
  qwen2.5-0.5b-instruct-q4" while the 1.5B finishes its answer; the opened
  row with Load now.
- `row-open.png`: the loaded 0.5B's opened row: Unload, Name for apps with
  Copy, Set as default, Context size ("About 937 MB at this size; up to 32K
  fits (estimate)."), Presets, both switches.
- `memory-dialog.png`: "huge-test-q4 may not fit" with the numbers, Load
  anyway and Cancel (cancelled).
- `advanced.png`: Engines and Advanced.

Broadway aborted three times during the run (`broadway-output.c:458` and
`broadway-server.c:1797`, its known bugs) and dropped one click; each time
the app was started again.

## What Kyle checks after release

The unit only runs once gimbal-nix enables it (the input bump at release)
and AI is on with at least one model.

1. `systemctl --user status gimbal-ai` after the update and turning AI on:
   active, `ConditionPathExists=%h/.config/gimbal-ai/run` met;
   `curl -s 127.0.0.1:13300/v1/models | jq '.data[].id'` lists the models
   by stable name (Kyle's Qwen4: `qwen4-35b-a3b-q4`).
2. AI → Local AI shows the status group and Advanced; an opened row has Load
   now, Set as default, Context size, the two switches and the name.
3. Turning AI off stops the unit (`systemctl --user is-active gimbal-ai` →
   inactive) and Local AI's parts disappear.
4. Maya through the director with the installed unit (done by hand on Dec
   13, above): one request to `qwen4-35b-a3b-q4` through 13300.
5. Pointing a client (Hermes, OpenCode) at `http://127.0.0.1:13300/v1` with
   a model name from step 1.

## Not done here

- Ollama, LM Studio, vLLM and Strata through the director for real (Ollama
  only in step 0's scratch server; the others fixture-tested).
- The director as Kyle's real unit (`gimbal-ai.service`): only built
  (`nix build`), never started; started by hand instead.
- Calibration (AI4b).
