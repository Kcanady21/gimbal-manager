# AI9: Speech (speech to text, read text aloud)

Built Dec 18, 2026 by Claude (Kyle: "Build AI9"), on 0.67.0 (`b6b31cd`).
Brief: `../gimbal-manager-prompts/AI9-speech.md`. The contract is
`docs/director.md`, **Speech (AI9)**.

## Step 0's answers (Dec 18, Kyle's desktop)

Packages from the system's nixpkgs (`nixos-26.11` at `58ac2f0`), run from
the store (`nix build`), never installed: `whisper-cpp` and
`whisper-cpp-vulkan` 1.9.5, `sherpa-onnx` 1.13.8, `ffmpeg-headless` 9.0.2.
Models downloaded to `/tmp/gimbal-ai9-step0/models` (2.6 GB, under the
10 GB line). **The processor numbers are pessimistic:** another program
("main", about 990% CPU, not mine) kept the load average near 15 the whole
time.

1. **whisper-server 1.9.5.**
   - Its help is in the brief's terms: `--inference-path`, `--convert`
     (nixpkgs wraps it with `ffmpeg-headless` 9.0.2 on its PATH), `-l`
     (**English unless `-l auto`**), `-ng` (processor), `-dev N`, `--tmp-dir`.
   - nixpkgs builds whisper.cpp against its own llama.cpp 1.0.0's ggml
     (`libggml.so.1` from `llama-cpp-1.0.0`); the plain build links Vulkan
     too.
   - `GET /health` → `{"status":"ok"}` once loaded (under a second).
   - **Which card:** Vulkan's order here is Mesa's (03:00.0, 11:00.0, the
     built-in 79:00.0). `DRI_PRIME=pci-0000_11_00_0` with `-dev 0` put it on
     11:00.0 (+318 MiB for base), `DRI_PRIME=pci-0000_03_00_0` on 03:00.0:
     that's what the director uses (Mesa only; NVIDIA's own driver ignores
     it).
   - Answers: `json` is `{"text": " First.\n Second.\n"}` (a leading space
     and line breaks: the director tidies it); `text` comes as
     `text/html`; `srt`, `vtt`, `verbose_json` (task, language, duration,
     text, segments) as OpenAI's. An empty file → 500 `{"error":"FFmpeg
     conversion failed."}`; no `file` → 400 `text/plain` "Invalid request".
     It sends `Access-Control-Allow-Origin: *` (not passed on).
   - Spanish was found and written correctly with `-l auto`.
2. **Whisper's speed and memory** (a 30-second English clip):

   | Model | Where | Ready | 30 s clip | Memory |
   | --- | --- | --- | --- | --- |
   | large-v3-turbo | 11:00.0 (Vulkan) | < 1 s | 0.5 s (mp3, webm, m4a), 0.96 s first (wav) | +1,818 MiB on the card |
   | large-v3-turbo | processor, 8 cores | 0.67 s | 5.6 s | 1,783 MiB peak |
   | large-v3-turbo q5_0 | processor, 8 cores | 0.34 s | 7.3 s | 789 MiB peak |
   | large-v3-turbo q5_0 | processor, 4 cores | 0.34 s | 12.3 s | 789 MiB peak |
   | base | processor, 4 cores | 0.23 s | 1.0 s | 298 MiB peak |

   The brief's lines hold: turbo on a card, turbo q5_0 with 8 cores, base
   below.
3. **sherpa-onnx-offline-tts 1.13.8** has no speech server (its websocket
   servers are speech to text only).
   - Kokoro's flags: `--kokoro-model --kokoro-voices --kokoro-tokens
     --kokoro-data-dir --kokoro-lexicon (a comma list) --kokoro-lang
     --kokoro-length-scale`; Piper's `--vits-model --vits-tokens
     --vits-data-dir --vits-length-scale`; `--sid`, `--num-threads`,
     `--output-filename`.
   - **Kokoro's voice names are in the model's own metadata**
     (`speaker_names`, 54 for v1.0: `af_alloy … em_santa`; `af_heart` is 3,
     sample rate 24000). The director reads them from the file, so a newer
     Kokoro needs no table.

   | Voice | Text | Speaking | With its start | Peak RAM |
   | --- | --- | --- | --- | --- |
   | Kokoro int8 | "Hi." | 0.82 s | 1.80 s | 254 MB |
   | Kokoro int8 | "Hello! This is how I sound." | 1.97 s | 3.02 s | 260 MB |
   | Kokoro int8 | 588 characters (29 s of speech) | 19.8 s | | |
   | **Kokoro full** | "Hi." | 0.15 s | 1.14 s | 453 MB |
   | **Kokoro full** | "Hello! This is how I sound." | 0.37 s | 1.36 s | 459 MB |
   | **Kokoro full** | 588 characters (29 s) | 3.67 s | 4.70 s | 596 MB |
   | Piper Lessac | "Hello! This is how I sound." | 0.04 s | 0.74 s | 128 MB |
   | Piper Lessac | 588 characters (28 s) | 0.63 s | 1.36 s | 273 MB |

   - **Changed from the brief: the full Kokoro model, not int8.** On this
     processor int8 is about five times slower (onnxruntime's int8 path),
     so the pick is `csukuangfj/kokoro-multi-lang-v1_0` (401 MB) at
     `f7b96bb`. The samples are in `AI9-samples/` (`kokoro-full.opus`,
     `kokoro-int8.opus`, `piper.opus`, the same paragraph) for Kyle to
     listen to.
   - Decision 2's line holds: the start costs about a second (Kokoro) or
     0.7 s (Piper), under 2 s, so one run per request stays.
4. **The output** is 16-bit PCM mono WAV: Kokoro 24 kHz (OpenAI's `pcm`
   rate), Piper 22.05 kHz (resampled for `pcm`). ffmpeg from the 30 s WAV:
   mp3 94 ms, opus 224 ms, aac 261 ms, flac 35 ms.
5. **Text:** `"--help"` as the text is read as an option; `--` before it
   fixes that (`-hello`, quotes, new lines and emoji were fine either way).
   Under `systemd-run` the working folder is home, so **paths must be
   absolute**. 4,096 characters through `systemd-run --wait --pipe`: fine
   (Piper, 19 s).
6. **Clients** (from their documentation, not run): Open WebUI's OpenAI
   speech engine posts `{model, input, voice}` to `/audio/speech` and plays
   the mp3 it gets; its speech-to-text posts the recording as `file` with
   `model` and reads `text`. SillyTavern's OpenAI-compatible speech sends
   `model`, `input`, `voice`, `speed` (and `response_format` where set).
   Neither needs the speech models in `/v1/models`. Running them against
   the director is on the hand-check list.
7. `pw-record` and `pw-play` are in `/run/current-system/sw/bin`.

## What was built

**The director (`gimbal-ai`)**
- `speech.rs` (library, no I/O but reading a model file): Kokoro's voice
  names from the ONNX metadata entry, the speaker id (the asked voice, the
  saved one, `af_heart`, the first), sherpa-onnx's arguments for Kokoro and
  Piper (absolute paths, `--` before the text, the lexicons or
  `--kokoro-lang`), whisper-server's arguments with `DRI_PRIME` or `-ng`,
  the card choice, OpenAI's `/v1/audio/speech` fields, WAV reading, PCM at
  24 kHz, and whisper-server's text tidied.
- `director/speech.rs`: the routes' work. Whisper in
  `gimbal-ai-speech-to-text`, started on the first request, reused, stopped
  when idle (`idle_unload_min`, else 10 minutes), off, its model changed,
  the director stopping, or dead; reading aloud one `systemd-run --wait`
  per request, one at a time with eight waiting; ffmpeg for mp3/opus/aac/
  flac; errors in AI4's shape; `status.speech`, the `speech` event, the
  log kinds; leftover units stopped at start. A `Host` trait stands between
  it and systemd-run, for the tests.
- `scan.rs`: Whisper files by name and magic, Kokoro and Piper folders;
  `model.rs`: `Format::{Whisper, Kokoro, Piper}`, `Kind`; `memory.rs`:
  their estimates from step 0.
- `recommend.rs` + `data/recommendations.json` (dated Dec 18): the
  `speech` picks; `recommend` answers them.
- `download.rs`: `all: true` (one `hf download` for the whole repo, the
  files listed from the Hub's tree first), `then.speech` and `then.voice`;
  speech models get no context or calibration.
- `settings.rs`: `speech` (both off out of the box); `settings.set`
  checks it. `protocol.rs`: `ModelInfo.kind`, `Status.speech`.
- `http.rs`: the three routes. `main.rs`: the Speech lines in
  `gimbal-ai status`.
- `nix/gimbal-ai.nix`: `GIMBAL_FFMPEG` (ffmpeg-headless from the store).

**Gimbal Manager**
- `local_ai_speech.rs`: the Speech section (after Engines): two rows with
  a switch, Install (when the program is missing) and, once ready, Test
  (Record five seconds with `pw-record`, then the words; or Speak a
  sentence, then `pw-play`), each saying how long it took. Turning a switch
  on asks first ("Turn on speech to text?", what it installs and
  downloads, what to expect, "Nothing is sent off this computer."), starts
  the director, opens the Store's page for the package when it's missing,
  asks AI-D12's drive and folder, and starts the download with
  `then.speech`; a model already found is used instead. Off cancels the
  switch's download. Removing a switch's model turns the switch off.
- `local_ai_page.rs`: speech models under their own **Speech** heading in
  Models, with "For speech to text"/"For reading aloud", Show in Files and
  Remove only (no context, loads, calibration or default).
- `local_ai_director.rs`: a switch that's on keeps the director running.
- `gm-core::local_ai`: `speech_package` (`whisper-cpp-vulkan` with a card,
  else `whisper-cpp`; `sherpa-onnx`), `speech_library_entry`.

**Differences from the brief**
- Kokoro's full model, not int8 (step 0, above).
- The request log has `bytes` (of the recording) instead of `audio_s`: the
  director doesn't read the form.
- The live check didn't load a chat model on the scratch director: a
  scratch director's swap could unload Kyle's own loaded model (his Maya,
  which the scratch director sees as "outside"). That Whisper never
  enters the swap queue is covered by the code (it has no slot) and the
  tests.
- No `#[ignore]` real-program test in the repo: the live check below runs
  the real programs through a real director instead.

## Tests

- **gimbal-ai `speech.rs`** (7): voice names from the metadata entry and
  the speaker id; the card choice (the other card, the screens' card with
  the reserve, the processor, nothing); whisper-server's arguments with
  `DRI_PRIME` and with `-ng`; Kokoro's and Piper's arguments (lexicons,
  `--kokoro-lang`, length scale, `--` before text that starts with `--`);
  OpenAI's speech fields and their errors; WAV to 24 kHz PCM (Piper's
  22.05 kHz resampled); whisper's text tidied.
- **`scan.rs`**: Whisper files by name and magic (two that aren't),
  Kokoro and Piper folders, a stray `.onnx` folder ignored.
  **`recommend.rs`**: the speech picks for a card, 8 cores, 4 cores, no
  AVX2; every pick names a 40-character revision and a size.
- **The director** (`speech_tests.rs`, 6, a stand-in Host with a fake
  whisper-server in a thread): off, not ready, then a transcription whose
  form reaches whisper-server byte for byte, tidied, one start reused,
  `-l auto`, on the processor here, status and log without the words;
  whisper's errors in words, `text` as text/plain, translations 404; the
  idle stop and the stop when turned off; reading aloud with Kokoro's
  voices (`bf_emma` → sid 2, OpenAI's `nova` → `af_heart`), speed, `wav`,
  `pcm`, mp3 refused without ffmpeg and made with a stand-in, bad speed,
  a web page's Origin refused, no text in the log; one at a time with eight
  waiting (11 at once: 9 answered, 2 busy); `models` lists `kind` and
  `/v1/models` doesn't list speech models; `settings.set` refuses a model
  of the wrong kind and a voice the model hasn't; no program → not ready
  in words.
- **`download_tests.rs`**: a whole-repo job in one `hf` run (no file
  named), its total from the Hub's tree.
- **gm-core**: the speech packages per card, the Library entry.
- **Gimbal Manager** (private display): the switches off out of the box;
  turning on asks with what it installs and downloads, writes the install
  down (the Store in a real run), asks drive and folder ("It needs
  1.6 GB."), downloads the turbo file with `then.speech`, saves the switch;
  Kokoro's dialog says 401 MB; Cancel leaves it off; the rows follow the
  status (downloading 41%, not installed → Install, ready → Test); off
  saves and cancels the switch's download. Speech models under their own
  heading with Remove and none of the chat rows. Words of the dialog, the
  rows and the Test answers.
- `scripts/check.sh` passes: fmt, clippy, **1,310 tests** on a private
  display (`headless.sh: private headless Mango`), the release build,
  `cargo deny`.

## Live check (Dec 18, Kyle's desktop)

A scratch director (`gimbal-ai serve --port 13390`, scratch `XDG_*`, its
runtime folder linking to the user manager's so `systemd-run --user`
works) with the real whisper.cpp (Vulkan), sherpa-onnx and ffmpeg from the
store. Kyle's own `gimbal-ai.service` was running and was never touched;
no `gimbal-ai-llama-cpp-*`/`vllm` units were running before (the scratch
director stops those as leftovers at start).

- Off: `speech_off`. On with no model: "Speech to text is still being set
  up: it has no model yet."
- Whisper's file already in place: `models.download … then.speech` ended
  at once and made it the switch's model. **Kokoro downloaded for real**
  with `all: true`: 377 files, 401 MB, one `hf` run, 15 s, then the
  switch's model (`kokoro-multi-lang-v1-0`, `af_heart`) and Ready.
- Transcriptions through the director: the first 2.0 s (Whisper's start,
  1.5 s, included), then 0.5 s for each 30 s clip (mp3, webm, Spanish
  wav, all correct and tidied); **on 11:00.0** (+1,826 MiB; the screens'
  card +18 MiB). `text` → `text/plain`; an empty file → 400 in words.
- Reading aloud: `wav` 1.7 s for the sentence, the 588-character paragraph
  as mp3 4.9 s (mp3, 24 kHz, mono), `pcm` with `bf_emma` 1.5 s, `opus` with
  text starting with `--` 1.3 s; speed 9 → 400. Read back through Whisper:
  "Hello, this is how I sound." and "a dash first". Samples in
  `AI9-samples/live-*.opus`. Nothing was played on Kyle's speakers.
- `idle_unload_min` 1: Whisper stopped after 63 s (`why=idle`), the card
  back to 45 MiB. Turning it off while running: stopped at once
  (`why=off`), then `speech_off`. Stopping the director: `why=stopping`.
- Found and fixed: whisper-server leaves its converted copy in the speech
  folder when a recording can't be read; the director now clears its
  files when Whisper stops.
- Gimbal Manager on a private Broadway display against the scratch
  director (`ai9-shots/`): `1-local-ai-speech-ready.jpg` (Models with the
  Speech heading, the Speech section), `2-speech-section.png` ("Ready ·
  whisper-large-v3-turbo · Running on the graphics card", "Ready ·
  kokoro-multi-lang-v1-0 · voice af_heart", Record and Speak),
  `4-reading-aloud-off.png` (off: its Test row gone),
  `3-turn-on-dialog.png` (turning it on again: "Gimbal installs
  sherpa-onnx (from NixOS, the package sherpa-onnx) and uses
  kokoro-multi-lang-v1_0, which is already on this computer. …"; the app
  ran with the system's PATH, where sherpa-onnx isn't installed).
  Cancelled; nothing installed.
- Afterwards: the scratch director, the app, `gtk4-broadwayd` and the
  bus stopped by PID; no `gimbal-ai-*` speech units left; 13390, 8087 and
  13310–13399 free; `/tmp/gimbal-ai9-*` deleted.

## Still to check by hand

- **A real microphone and speakers** on Kyle's desktop: Record and Speak
  (pw-record for 5 s, pw-play); not tried, so nothing touched his
  microphone or speakers.
- **Installing the programs** through the Store (`whisper-cpp-vulkan`,
  `sherpa-onnx`, about 1.1 GB and 360 MB with what they need) with Kyle's
  password, then turning a switch on from scratch, with its download.
- **Open WebUI or SillyTavern** against the real director (speech to text
  and reading aloud).
- **Through the tailnet door** from another device (the routes are on it;
  not tried live).
- **The laptop:** the no-card picks (turbo q5_0 or base, Kokoro), the
  processor's speed, battery.
- **NVIDIA:** `DRI_PRIME` is Mesa's; on NVIDIA's own driver Whisper uses
  its first card.
- After the update, restart the `gimbal-ai` user unit (its environment
  gains `GIMBAL_FFMPEG`). Kyle's running unit predates 0.65's `GIMBAL_HF`
  too, so it needs the restart anyway.

## Released

Dec 18 (Kyle: "Release AI9"):
- **Gimbal Manager 0.68.0:** `ea48638` (the version), then `56bc51a`, a
  test-only fix: P6d's `an_installers_questions_are_answered_through_its_own_terminal`
  started its 30 s clock before waiting its turn on the lock the real
  sandbox tests share, so it failed twice under a load average of 28 (it
  took 10 s alone). Its clock now starts once it has the lock. Tag
  `v0.68.0` at `56bc51a`; check.sh passed on it (1,310 tests).
- **gimbal-nix:** main = stable = `a547255` (the input bump, CHANGELOG
  0.68.0, "Gimbal OS 4c00867." under 0.67.0). Kyle's system built from it
  (`gimbal-manager-0.68.0`); its `gimbal-ai` unit has `GIMBAL_FFMPEG` and
  `GIMBAL_HF`.
- **Package cache:** gimbal-cache `eb7bf5d`, 14 paths, verified.
- After the update: restart the `gimbal-ai` user unit.
