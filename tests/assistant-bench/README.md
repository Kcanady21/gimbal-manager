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

Earlier, on the 6-line test (`docs/notes/P6c3a-assistant.md`): Hy4-Flash (Maya) right in 12–31 s; Qwen 3.5 9B
(since deleted) right in 7–16 s after the fixes, 150–164 s at "low".
