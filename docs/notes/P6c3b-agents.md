# P6c3b: Claude Code and OpenCode as the assistant

Built Dec 3, 2026. Scope: `../gimbal-manager-prompts/SCOPE-APPS.md`, P6c3.

## What it adds

Two more providers on Settings → Assistant, for people who already use one of these programs and are signed in
to it:

- **Claude Code (your Claude sign-in)**: the `claude` program; the model is optional (`sonnet`, `opus`, a full id,
  or blank for Claude Code's own choice). Thinking "A little" or "None" sends `--effort low` (Claude can't turn
  thinking off); "As the model likes" sends nothing.
- **OpenCode (its own model settings)**: the `opencode` program; the model is optional and written
  `provider/model` as OpenCode names it (blank: OpenCode's own choice). Gimbal's thinking setting is hidden for
  OpenCode: it is a per-model "variant" set in OpenCode and named in the model field (`provider/model#variant`).

Neither has a key or address row: Gimbal never sees or stores their sign-in. The privacy line says the lines go
through the program to its model, and that the program gets no tools. When the program can't be found the page
says so. Gimbal looks on `PATH`, then in `~/.local/bin`, `~/.opencode/bin`, `~/.claude/local`,
`~/.npm-global/bin` and `~/.bun/bin`. An app started from the desktop menu may not have those on its `PATH`.

Codex isn't installed here, so it isn't offered. Its flags have to be checked against an installed copy first.

## How a run works (`gm_core::assistant::agent_run`, `gm_system::assistant::ask_agent`)

The same message as the API providers (lines, recipes, looked-up candidates, the script) goes to the program on
**standard input**. The program runs in **an empty folder of its own** under the cache, so no project's settings,
`CLAUDE.md` or `AGENTS.md` are picked up. The run is wrapped in `timeout --kill-after=10 600`, and the folder is
removed afterwards.

**Claude Code** (flags checked against 2.1.325's `--help`):

```
claude -p --tools "" --restricted --strict-mcp-config --disable-slash-commands --permission-mode dontAsk
       --no-session-persistence --output-format json --json-schema <the list's schema>
       --system-prompt <SYSTEM_PROMPT> [--model M] [--effort low]
```

- `--tools ""` gives it no tools. `--restricted` also drops the command-running tools and WebFetch, and ignores
  the user's settings files. `--strict-mcp-config` drops MCP servers. `--disable-slash-commands` drops skills.
- The answer is read from `structured_output`, or from the `result` text if that's missing. An `is_error` result
  is shown as "Claude Code said: …".
- **Not run against the real service:** that uses Kyle's subscription and needs his yes. Tests use a stand-in
  program that records its arguments, standard input and folder.

**OpenCode** (checked with 2.2.6): `opencode run` has no flag that turns tools off. Gimbal writes a private
config file (mode 0600) and passes it with `OPENCODE_CONFIG`. OpenCode merges it with the user's own config,
so their providers and sign-ins still work:

```json
{ "agent": {
    "gimbal-translate": { "mode": "primary", "prompt": "<SYSTEM_PROMPT + the schema>",
                          "permission": { "*": "deny" } },
    "title": { "disable": true } } }
```

```
opencode run --standalone --archived --agent gimbal-translate --format json [--model provider/model]
```

What was checked, with a local stand-in server that recorded OpenCode's requests:

- `opencode debug agents` shows the agent with `{"action": "*", "resource": "*", "effect": "deny"}` after the
  defaults, the same pattern OpenCode's own no-tool agents (`title`, `summary`) use.
- **Tools.** The model request's `tools` list holds only `skill`, OpenCode's skill loader. It can't be removed in
  2.2.6: `tools: {"skill": false}` and a `skill` deny rule both leave it listed. The deny rule refuses the call,
  and loading a skill only reads instructions, so nothing can run. No `bash`, `edit`, `read` or MCP tool is offered.
- **One request.** With `title` off, the lines go out once (by default OpenCode sends them twice: once to name the
  session).
- **The system prompt.** The agent's `prompt` replaces OpenCode's coding prompt. OpenCode still appends a short
  environment block (the empty working folder, the date and the platform).
- **`steps: 1` is not used.** It makes OpenCode add a "maximum steps reached" message to the conversation.
- **Input.** `opencode run` reads the message from standard input when no message argument is given.
- **Output.** `--format json` prints one event per line. The answer is the last `{"type": "text"}` part's
  `part.text`. Errors arrive as `{"type": "error", "error": {"message": …}}`, for example "Model unavailable:
  nope/x". When the server is down, OpenCode retries for about 80 s before that error.
- **Shape.** OpenCode can't require the answer's shape, so the schema is added to the prompt. `parse_answer` now
  also reads the object out of a reply that has a sentence around it (from the first `{` to the last `}`).

## End-to-end with a real local model

OpenCode 2.2.6 through the real code path (`gm-assistant ask`, release build) against Inkling 2 Mini SQ-10 on
Strata (port 8081). A scratch `XDG_CONFIG_HOME` held an OpenCode config with a `local` provider for it, so Kyle's
own OpenCode config wasn't touched. Settings: provider `opencode`, model `local/inkling-2-mini-sq-10`. Three lines
(`apt-get install -y jq curl`, `systemctl enable --now nginx`, `apt-get install -y libssl3`):

- answered in **13 s** (8 s of it the model: 559 tokens at 75 tok/s);
- the list came back in the required shape, one entry per package;
- all four entries were "unsupported", with reasons. That's right here: `ask` sends no package lookups, and the
  prompt says to prefer unsupported over guessing;
- the run's folder was gone afterwards.

## The 22-line test (Dec 3, with Kyle's yes for the Claude Code runs)

Run from the desktop with `tests/assistant-bench/host/run.sh` (lookups forwarded to the build VM):

| Provider, model | Right (of 22) | Harmful | Model time |
|---|---|---|---|
| OpenCode, `strata/qwen3.6-35b-a3b-ud-q4_k_xl#nothink` | 22, 22, 22 | 0 | 15.5–16 s |
| OpenCode, same model without the variant | 21 (one run) | 0 | 425 s |
| Claude Code, `haiku` | 21, 21, 21 | 0 | 16–22 s |
| Claude Code, `sonnet` | 20, 21, 20 | 0 | 10–13 s |

**Thinking through OpenCode.** OpenCode sends no thinking setting, so Qwen 3.6 thought for 24,579 tokens (about
6 minutes). Gimbal can't change that from its own config: checked against the stand-in server, OpenCode 2.2.6
drops an agent's `options` (old style) and `request.body` (new `agents` style) for an OpenAI-compatible provider.
A **model variant** does reach the server: `"variants": {"nothink": {"reasoningEffort": "none"}}` (old style;
`reasoning_effort` works too) or `"variants": [{"id": "nothink", "body": {"reasoning_effort": "none"}}]` (new style),
picked as `provider/model#nothink`. That's why the thinking row is hidden for OpenCode: the user sets thinking with
a variant in OpenCode and names it in the model field. Kyle's config got that variant on Qwen 3.6 (Dec 3).

**Claude's misses are careful ones.** Both models say "unsupported" for `libzmq5` because the lookup never offers
`zeromq` (it isn't found by name); Qwen guessed `zeromq` right. Sonnet twice left the Docker group line
unsupported instead of using the recipe. Neither picked a harmful package.

## Tests

- gm-core: `agent_programs_need_no_key_or_address`, `claude_code_runs_with_no_tools`,
  `opencode_runs_a_no_tool_agent`, `agent_replies_are_read`.
- gm-system: `claude_code_gets_the_message_on_stdin_in_an_empty_folder`,
  `opencode_gets_its_no_tool_agent_in_a_private_file`, `an_agent_that_stops_says_why`. These use stand-in programs
  that record their arguments, standard input, folder and config.
- gm-ui: `agent_programs_on_the_assistant_page_have_no_key_or_address`.
