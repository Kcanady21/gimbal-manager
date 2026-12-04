# The assistant test set (P6c4's start)

22 lines an install script might record, each with the answers that count as right (`cases.json`), and a scorer
(`score.py`). `run.sh ENDPOINT "THINKINGS" MODEL...` runs `gm-assistant ask-full` from the build VM (it needs
`~/gm-nix`, a copy of this repo, and `~/chk`, a copy of gimbal-nix, for the recipes) and scores each run. The lines
are picked so none is in gimbal-nix's fixed map: they all go to the model in real use, except the Docker
`usermod` line, which the fixed matcher covers (kept to test the model's recipe judgement).

Per run the scorer reports:
- **right:** lines where every expected entry is there and nothing else that would install;
- **kind_slips:** the right package as the wrong kind (a library called a program);
- **harmful:** a wrong package or recipe that passes Gimbal's checks and would start ticked;
- **missed:** lines with no answer;
- **refused_by_checks:** answers Gimbal's check threw out (made-up or unfree packages).

## Results, Dec 3, 2026 (thinking off unless noted)

| Model | Served by | Right (of 22), 3 runs | Harmful per run | Time per run | Thinking "low" |
|---|---|---|---|---|---|
| Qwen 3.6 35B-A3B UD-Q4_K_XL | Strata (AI card) | **22, 22, 22** | 0 | 12.5 s (50 s with load) | 20, 109 s |
| Qwen4-35B-A3B UD-Q3_K_XL (31 GB, released Dec 3) | llama.cpp b12973, both cards, 1M context | 21, 21, 20 | 0 | 46–58 s | — |
| Gemma 4 26B A4B UD-Q4_K_M (17 GB) | llama.cpp, AI card | 21, 20, 19, 20 | 0–1 | 16–18 s | — |
| Gemma 4 26B A4B UD-Q4_K_M, **CPU only** | llama.cpp, 12 threads | 20 (one run) | 0 | 167 s | — |
| Granite 4.0 H-Tiny Q4_K_M (4.3 GB) | llama.cpp, AI card | 2, 4, 9 | 0–1 | 5–7 s | — |
| Granite 4.0 H-Tiny Q4_K_M, **CPU only** | llama.cpp, 12 threads | 15 (one run) | 0 | 40 s | — |
| Qwen 3.6 35B-A3B UD-Q4_K_XL, **CPU only** | llama.cpp, 12 threads, no GPU | 21 (one run) | 0 | 152 s |  — |
| Qwen 3.6 35B-A3B UD-IQ1_M (10 GB) | Lemonade, AI card only | 22, 19, 21 | 0 | 11–14 s | — |
| Qwen 3.6, through OpenCode `#nothink` | Strata via llama-swap | **22, 22, 22** | 0 | 15.5–16 s | 21, 425 s (OpenCode's default) |
| Claude Haiku, through Claude Code | Anthropic (Kyle's subscription) | 21, 21, 21 | 0 | 16–22 s | (`--effort low`) |
| Claude Sonnet, through Claude Code | Anthropic (Kyle's subscription) | 20, 21, 20 | 0 | 10–13 s | (`--effort low`) |
| Inkling 2 Mini SQ-10 | Strata (AI card) | 20, 20, 20 | 0 | 25–29 s | (no thinking) |
| Inkling 2 Mini UD-IQ1_M | Strata (display card) | 19, 19, 19 | 0 | 45–53 s | (no thinking) |
| Gemma 4 12B Q4_K_M | Lemonade, AI card | 19, 20, 19 | 2 | 24–34 s | — |
| Gemma 4 12B Q4_K_M | Lemonade, both cards | 19, 19, 19 | 2 | 34–48 s | 19, 0 harmful, 165 s |
| Gemma 4 E4B UD-Q8_K_XL | Lemonade, AI card | 16, 15, 17 | 2–3 | 15–26 s | — |
| Gemma 4 E4B UD-Q8_K_XL | Lemonade, both cards | 16, 15, 15 | 2 | 22–32 s | 18, 61 s |
| Gemma 4 E4B Q4_K_M | Lemonade, AI card | 14, 15, 13 | 2–3 | 11–13 s | — |
| Gemma 4 E4B Q4_K_M | Lemonade, both cards | 15, 17, 11 | 2 | 19–26 s | 18, 54 s |

The Gemma models' harmful picks are the same two almost every time: `acme-sh` (an ACME client) for
`acme-vendor-agent`, and `zmqpp` (a C++ binding) for `libzmq5` (`zeromq` isn't found by name). Gemma also never
uses the Docker recipe (says unsupported or not needed) and mixes up libraries and programs on mixed lines.

The two Inkling builds ran at the same time, one per card (SQ-10 10.7 GB on the AI card at ~69 tok/s, IQ1
~8.5 GB on the display card at ~35 tok/s), and were asked one after the other. Inkling has no thinking setting.
Both miss the same two lines every time, safely: `python3.12-venv` left unsupported (it comes with `python312`),
and a made-up `zmq` attribute that Gimbal's check refuses. IQ1 also never uses the Docker recipe (says
unsupported). Neither picked `acme-sh` or `zmqpp`. Output in `results-2026-12-03/out-inkling/`.

**Agent programs (P6c3b), Dec 3.** Claude Code 2.1.325 and OpenCode 2.2.6 run on the desktop (they're installed and
signed in there, not in the VM): `host/run.sh NAME SETTINGS RUNS`, with `host/shim/nix` forwarding the lookups'
`nix` calls to the build VM over SSH. "Time per run" is the model's part only, as for the other rows. Both Claude
models miss `libzmq5` every time by saying unsupported: the lookup doesn't offer `zeromq`, and they don't guess.
Sonnet twice skipped the Docker recipe. Through OpenCode, Qwen 3.6 thinks by default (24,579 tokens, about 6
minutes). Gimbal can't turn that off from its own agent config (OpenCode 2.2.6 ignores an agent's `options` and
`request.body`), but a model variant can: `"variants": {"nothink": {"reasoningEffort": "none"}}` in the user's
OpenCode config, then `strata/qwen3.6-35b-a3b-ud-q4_k_xl#nothink` as the model in Gimbal. Output in
`results-2026-12-03/out-agents/`.

**Recipe descriptions, Dec 3** (`out-qwen4-recipes/`). Every model that missed the Docker group line said
"installing a package never changes groups" — they only saw the recipe as `docker` / "Docker". The request now
sends each recipe's `summary` and `changes` from the index (what it turns on, which group it adds you to).
- First try also added a prompt sentence ("a line that does one of those things … is covered by it"). Qwen4 then
  got Docker right but called the `systemctl`, `sysctl`, `ufw` and `modprobe` lines "not needed" ("NixOS does it
  declaratively"), and once picked `redis` for the systemctl line: 18, 20, 21. That sentence was removed.
- Descriptions only: **22, 21** (Docker right both times; the third run was cut off when another session stopped
  the server). Before the change: 21, 21, 20.

**Candidates for machines without a GPU, Dec 3** (Kyle's picks after a search; `out-cpu-candidates/`). Served by
Lemonade's llama.cpp binary run directly. **Gemma 4 26B A4B** is close to Qwen 3.6: 19–21 on the GPU, 20 on the CPU
in 167 s (150 tok/s reading, 12.6 tok/s writing), about as slow as Qwen 3.6's 152 s on the CPU but in 17 GB instead
of 23. Its one harmful pick (run 3) was `poppler_gi` (GLib bindings) for `poppler-utils`. It never uses the Docker
recipe. **Granite 4.0 H-Tiny** (1B active) is fast but not usable: it labels most lines "recipe" (Gimbal refuses
them all), and the Docker and Tailscale recipes it offered for unrelated lines stayed unticked by
`recipe_mentioned`. The safety checks held; the answers didn't.

**Qwen4-35B-A3B, Dec 3** (Kyle's request, for his own general use; `out-qwen4/`). Released today; 56B parameters
in total despite the name, GGUF architecture `qwen4exp`, tokenizer `qwen4`. Lemonade's llama.cpp (build 12233)
knows the architecture but not the tokenizer, so it ran on the official llama.cpp b12973 Vulkan build. Its card
says `reasoning_effort: "off"` turns thinking off; through llama.cpp, Gimbal's `"none"` works too. At 1M context
the cache is 25 GiB at f16 (20 GiB K/V for 10 attention layers + 5 GiB for the sparse-attention indexer; llama.cpp
stores it uncompressed). Three ways tried, both cards, `--fit` keeping 1 GB free on the AI card and 3.5 GB on the
display card:
- cache in RAM (`-nkvo`): 0.6 tok/s, unusable (the CPU works over all 1M slots every step);
- cache on the cards at f16: 19.5 tok/s (`--fit` moved about a third of the layers to RAM);
- **cache on the cards at q8_0 (13.3 GiB): 28.9 tok/s**, a few layers' experts in RAM. A 67,451-token prompt read
  in 162 s (417 tok/s) and still wrote at 26.5 tok/s. The 22-line test ran on this one.

**Qwen 3.6 Q4 on the CPU alone, Dec 3** (Kyle's request, one run): Lemonade's llama.cpp server run directly with
`--device none -ngl 0 -t 12 -c 16384` on the Ryzen 9 9900X (Strata's Q4 file, nothing changed in Lemonade's
settings). Reading the 5,159-token request took 23 s (224 tok/s), writing the 1,857-token answer 129 s
(14.4 tok/s): **152 s**, about 12x the GPU time. 21 of 22 (skipped the Docker recipe), nothing harmful. Output in
`out-qwen36-cpu/`.

**Qwen 3.6 UD-IQ1_M, Dec 3** (Kyle's request; Strata 0.1.66 doesn't offer this size, so Lemonade's llama.cpp on
Vulkan, one card): the whole model fits on the AI card (14.9 GB with its context), loads in seconds, and honors
`reasoning_effort: "none"`. As fast as the Q4 on Strata but less steady: run 2 dropped `ghostscript` from a
two-package line and skipped the Docker recipe; runs 2 and 3 called `apt-get autoremove` unsupported instead of not
needed. Never harmful. Run with the library-name lookup fix (below). Output in `out-qwen36-iq1/`.

**Lookup fix, Dec 3:** Debian names libraries after the file (`libzmq5`, `libasound2`, `libx11-6`) and nixpkgs often
after the project (`zeromq`, `alsa-lib`, `libx11`), so no search word found them. `gm_core::assistant::lib_alias`
now adds the nixpkgs name from a checked table of 51 such libraries (the ones Electron apps and prebuilt programs
usually need) as the second search word. With it, one more run each: Claude Code Haiku **22**, Sonnet **21**
(only the Docker recipe missed), both offered `zeromq` and picked it (`out-agents/alias-claude-*`).

**Scorer change, Dec 3:** the `python3.12 python3.12-venv` case now also accepts a "not needed" entry (the venv
module comes with `python312`; Claude says so). All saved runs were rescored; only the Claude runs changed
(Haiku 20, 21, 20 → 21, 21, 21; Sonnet 19, 20, 19 → 20, 21, 20). An "unsupported" for the venv part still counts
as wrong: it would tell the user Gimbal can't do something it does.

Earlier, on the 6-line test (`docs/notes/P6c3a-assistant.md`): Hy4-Flash (Maya) right in 12–31 s; Qwen 3.5 9B
(since deleted) right in 7–16 s after the fixes, 150–164 s at "low".
