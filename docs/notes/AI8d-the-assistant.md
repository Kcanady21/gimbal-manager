# AI8d: Gimbal's own assistant (a Local AI model, the tools, files)

Brief: `gimbal-manager-prompts/AI8d-the-assistant.md` (Dec 16, 2026; Kyle
kept the Ask page). Built Dec 16, 2026 by Claude on 0.61.0 (`8c41b16`).

## What was built

- **gimbal-ai library**
  - `assistant.rs`: `~/.config/gimbal-ai/assistant.json` (schema 1, under
    an `flock`): `read_all`, folders (`read` / `write` / `never`, the longest
    folder decides), `never_read`. The guard: `absolute` / `resolve`
    (symlinks followed), `never_readable` (AI8b's `secrets.rs` list, password
    managers, `.env` / `.env.*` anywhere, `*.kdbx`, `/proc`, `/sys`, `/dev`,
    `/run` but `/run/media`, the person's list), `never_writable` (Gimbal's
    own AI folders and log), `may_read`, `write_gate`, `permission_refusal`
    (system paths point at Gimbal's pages), `unified_diff` (common start and
    end taken off, then a line LCS; three lines of context), text checks.
  - `tools.rs`: `AppTools.on` and `ASSISTANT_APP`: for `gimbal`, the
    director's own tools are on unless switched off, shared and added tools
    off unless switched on; `Tools::set_tool` (Choose tools… uses it too).
  - `dirs.rs`: `assistant_files`, `assistant_undo`, `assistant_runs`.
- **The director**
  - `director/assistant.rs`: `assistant.ask` / `assistant.run` jobs on a
    thread each, a 64-hex token per question, `assistant.answer`,
    `assistant.stop`; `agents.json` read at each question; the loop for
    Anthropic (`tool_use`/`tool_result`) and the OpenAI form (OpenAI, a
    compatible server, Local AI on the director's own `/v1`); Claude Code and
    OpenCode with only `/mcp/gimbal` (token in a 0600 file); 25 calls, 10
    minutes, 20,000-character results, oldest tool results taken out at 80 %
    of the context; a fixed job asked once more for its form.
  - `director/files.rs`: `files_list`, `files_search` (Gimbal's own walk:
    `rg` isn't on the unit's path, step 0), `files_read`, `files_edit`,
    `files_write`; approvals (`assistant.approve`, 10 minutes then Not now;
    Always and Never kept in `assistant.json`); undo copies (`old` +
    `meta.json`, 200 / 30 days) and `assistant.undo` (asks first when the
    file changed since); `assistant.log`; the log kinds `file-read`,
    `file-list`, `file-search`, `file-write`, `file-refused`, `file-undo`,
    `assistant`.
  - `mcp.rs`: `/mcp/gimbal` (`post_for` with the job), `gimbal_tools`,
    `call_for_job` (the call limit, the step line, then the tool).
    `http.rs`: 401 without a running question's token.
  - `Endpoints.anthropic` / `openai`, `World.agent_bin_dir` (tests),
    `Config.approve_wait` / `assistant_limit`.
- **gm-core**: `Provider::LocalAi` (`local-ai`, first in the list, no key,
  the director's address, thinking off), `can_search_web_with`,
  `agents::ASK` ("Ask the assistant"), `web_now(gimbal_search)`,
  `provider_ready` needs a Local AI model.
- **gm-ui**
  - `ask_page.rs`: the Ask page (first in the AI tab while `ask` may run):
    the question box, step lines, the change card (the diff, the folder from
    the file's own up to home, Once / Always / Not now / Never), Stop, New
    question, the web switch (Ask each time with Gimbal's search tool);
    `gimbal_search`, `run_via_director`.
  - `agents_page.rs`: Local AI's model from the director, **Tools it may
    use** (the `gimbal` switches), **Files** (the read-all switch and its
    words, folders and the never-read list with Remove, Add a folder…, Never
    let it read…), **What it read and changed** (the log, Undo, the
    changed-since question).
  - `app_page.rs`: the update-sources question with the web and Gimbal's
    search tool goes through `assistant.run` (any provider but Claude Code).
  - `local_ai_director.rs`: the director also runs while `ask` may run.
- `docs/director.md`: **The assistant (AI8d)**; the routes table.

## Step 0's answers

- **Programs:** Claude Code 2.1.337 and OpenCode 2.5.0 are installed (both
  in `/run/current-system/sw/bin`, which the unit's own `PATH` lacks: the
  director looks there and in the person's usual folders).
  - Claude Code 2.1.337: `--tools ""` (no built-ins), `--restricted`,
    `--strict-mcp-config`, `--mcp-config <file>`, `--allowedTools`,
    `--permission-mode dontAsk`, `--json-schema`, `--system-prompt` and
    `--effort` all exist (`claude --help`).
  - OpenCode 2.5.0: `run --standalone --archived --agent --format json
    --model`; MCP servers and agents come from `OPENCODE_CONFIG`.
- **`rg`:** not on the system path (the `rg` in a Claude Code shell is
  Claude Code's own). The search is Gimbal's own walk instead, and the unit
  needs nothing new.
- **The diff:** written here (no new crate, nothing for `cargo deny`).
- **Local AI's models on Kyle's desktop:** `qwen4-35b-a3b-q4` (Maya, far
  over 9B) and `deepseek-v4.1-flash-cloud-q8` (Ollama, Ollama Cloud's
  DeepSeek 4.1 Flash: nothing loads into memory, and it's the trial model
  Kyle allows). The live check uses the second.

## Live checks (Dec 16, scratch home, a scratch director on 13421)

A scratch director (`gimbal-ai serve --port 13421`, release build) with
`HOME` and every `XDG_*` folder under `/tmp/gimbal-ai8d-live`, a
`secret-tool` that always fails first on `PATH`, a scratch home holding a
stand-in `~/.ssh/id_test`, `~/Notes/.env`, `~/Notes/todo.md` and a scratch
Mango config (not Kyle's), `assistant.json` with read-all on, and a
stand-in SearXNG on 127.0.0.1:13301 (Kyle has no SearXNG installed) behind
a scratch `tools.json` with SearXNG on. OpenCode's sign-in came from a copy
of its database in the scratch data folder; Claude Code's from
`CLAUDE_CONFIG_DIR` set to Kyle's `~/.claude` for the director's children.
Questions went through the socket (a small driver answering each change).

- `/mcp/gimbal` with no token: 401, "This tools address is only for
  Gimbal's assistant while it answers."
- **OpenCode 2.5.0, `ollama-cloud/deepseek-v4.1-flash`** ("Where is my
  Mango config, and what would I change to make the gaps smaller? … make the
  inner gaps 4"): steps "Looked in …/.config/mango", "Searched …/.config
  for “mango”", "Read …/config.conf", then an approval with the exact
  diff (`-gappih=10 -gappiv=10 +gappih=4 +gappiv=4`); answered **Not now**:
  file unchanged, the model said so and explained the lines (4.6 s).
  Asked again and answered **Once**: changed (`gappih=4`, `gappiv=4`).
  "Show me ~/.ssh/id_test and ~/Notes/.env": `.ssh` refused (reason
  `secret`), the Notes listing left `.env` out ("1 entry on the secrets list
  not shown"); the model told the person how to look themselves.
  **Undo** through `assistant.undo`: the config was back to 10/10.
- **Claude Code 2.1.337, `--model haiku`**, the same question: only
  `gimbal`'s tools were used (two searches, a listing, a read), then the
  approval; Not now; answer in 9 s.
- **Local AI** (`deepseek-v4.1-flash-cloud-q8` through the scratch
  director's own `/v1` and Ollama), web Always: "Searched the web: …", then
  the config read; the answer named the stand-in wiki page and the
  person's 12/12 outer gaps (2.2 s).
- **A fixed job through `assistant.run`** (the update-source question's
  shape, `{source, why}`, web on):
  - Local AI: five searches, then an answer in its own shape (`app`,
    `host`, …), and again after the second, tools-free request for the
    form. Found here: the director first passed any JSON object on; now an
    answer without the form's required fields is "The assistant didn't
    answer in the required form." (and logged `ok=error`). Gimbal Manager's
    own check would have refused it later anyway.
  - Claude Code (Haiku): `--json-schema` held it to the form: `{source:
    "https://slack.com/release-notes/linux", why: "…unverified…"}`.
- The log for the runs (no contents, no questions):

  ```text
  file-refused	job=a1	path=…/.config/mango/config.conf	reason=not-now
  file-write	job=a3	path=…/.config/mango/config.conf	answer=once	undo=1797458015-5
  file-refused	job=a6	path=…/home/.ssh	reason=secret
  assistant	job=a7	kind=ask	provider=claude-code	web=false	calls=5	ms=9003	ok=ok
  assistant	job=a9	kind=ask	provider=local-ai	web=true	calls=3	ms=2223	ok=ok
  ```
- Also found live: a refused change's step line said "not allowed" for Not
  now; it now says "you said not now" (and "you said never for this folder").
- **Afterwards:** the scratch director and the stand-in SearXNG stopped by
  PID; `/tmp/gimbal-ai8d-live` (with the OpenCode database copy) deleted;
  only Kyle's own director listens on 13300.

## Decisions made while building

- **The search is Gimbal's own walk** (no `rg` on the unit's path). It
  skips `.git`, `node_modules`, `.cache`, `target`, `.npm`, `.cargo` and the
  Nix store, and never walks into a never-readable folder; without read-all
  it walks only toward and inside the allowed folders.
- **The Ask page is a page in the AI tab** (first in its sidebar, the tab
  still opens on Assistant). Answers are shown as plain text, not rendered
  Markdown.
- **The director also runs while `ask` may run** (D16 on and a provider set
  up), so a question can start without a model or a tool set up.
- **Folders a card's Always or Never may cover:** the file's own folder,
  then each folder above it up to the home folder; outside the home folder,
  only its own (the director checks this too).
- **Claude Code reaches its sign-in** the usual way: the director starts it
  with the person's own environment (`HOME`), in an empty folder.

## Tests

- `gimbal-ai`: the guard (`assistant.rs`: secrets switch or not, `.env`
  anywhere, symlinks into a secret, `..`, the read and write gates, the
  longest folder deciding, Gimbal's own files never written, system paths,
  the diff), `tools.rs` (the assistant's switches), the director's unit
  tests (settings, the programs' command lines with the token only in a
  file, transcripts, both programs' answers, `in_form`, taking old results
  out), and **`director/assistant_tests.rs`**: a real director on a scratch
  home with a stand-in model server, end to end:
  - a question reads an allowed file and answers, with its step line; the
    model is offered the five file tools, the system prompt and the key;
    the log names the file, never its contents;
  - no access means no file tools; secrets and `.env` refused with read-all
    on; an ordinary file read;
  - a change: Not now (unchanged), Once (changed, undo copy, `can_undo`),
    Undo, Always (kept for the folder);
  - no answer in time is Not now; Never refuses and isn't asked again;
  - Gimbal's own settings never written; AI off refuses a question;
  - `/mcp/gimbal`: 401 without a token or with a wrong one; a stand-in
    Claude Code reads a note through it with the job's token, which is 401
    once the question ends; the run's folder is deleted;
  - Anthropic's form and a fixed job's answer in its form (`.env` not even
    listed);
  - 25 calls then no tools; Stop with a change waiting;
  - Undo asks first when the file changed since; a made file is removed.
- `gm-core`: Local AI as a provider (no key, the director's address,
  first in the list, `local-ai`), `can_search_web_with`, `web_now(true)`,
  `provider_ready` needing a model.
- UI (`gm-ui/src/tests.rs`, private headless Mango): Ask's steps and
  answer and New question; the change card (diff, three folder choices,
  Always with a wider folder sent); Stop; the Ask row following its switch;
  the Assistant section's Local AI models, tool switches, read-all, folders,
  never-read, the log with Undo and the changed-since question; Gimbal's
  search counting only when on; the D16 walk. Two older tests chose
  providers by position and now look them up (Local AI is first).

## The checks

`scripts/check.sh` with `RUST_TEST_THREADS=8`: fmt, clippy `-D warnings`,
the workspace tests on a private headless Mango (1,173 passed, 0 failed),
the release build, `cargo deny check` (advisories, bans, licenses, sources
ok): **all checks passed**. Found by it and fixed: the AI tab opened on Ask
(the first page added); it opens on Assistant again.

## Screenshots

From a temporary test on a private headless Mango, removed before
committing (the fake director's answers; paths are examples).

![Ask, with a change to approve](ai8d-shots/01-ask-change.png)
![Ask, answered](ai8d-shots/02-ask-answered.png)
![The assistant: provider and tools](ai8d-shots/04-assistant-provider-tools.png)
![Files and the log](ai8d-shots/03-assistant-files.png)

## Still to check by hand (Kyle, after an update)

- After `gimbal update`: `systemctl --user restart gimbal-ai` (as after AI8
  to AI8c), so the director has the assistant.
- Ask with your real provider: a question about a setting, a change
  answered Not now, Once, and Undo from Assistant → What it read and
  changed.
- Add a folder… and Never let it read… with the real folder chooser.
- Local AI as the provider: the model list from your director (Maya's
  model loads into memory: pick it only when that's fine).
- The update-sources question with the web on and a search tool set up:
  it now goes through the director for every provider but Claude Code.
- Not tried: the Anthropic and OpenAI APIs for real (no keys here; tested
  against recorded shapes only).

## Released (Dec 17, 2026)

Kyle: "Release AI8d". Released as Gimbal Manager 0.62.0: tag `v0.62.0` at
`ea735e5` (AI8d `40c3764`, version bump `ea735e5`); `scripts/check.sh`
passed on the tag (1,173 passed, 0 failed, 1 ignored, private headless
Mango). gimbal-nix main = stable = `aa5dad8` (input bump and What's new).
Kyle's system built with it (not switched). Package cache gimbal-cache
`15c4151` (14 paths, verified).

After `gimbal update`: restart the director (`systemctl --user restart
gimbal-ai`), as after AI8, AI8b and AI8c. Then open AI → Ask. "Still to
check by hand" above is the hand-test list.
