# D16: agent settings, every agentic function in one place

Built by Claude, Dec 5, 2026 (Kyle: "Build as written"). Brief:
`../gimbal-manager-prompts/D16-agent-settings.md` (AG1–AG9, Claude's
defaults, built as written). Screenshots and the check log are in
`../gimbal-nix-prompts/d16-logs/`. Released as v0.7.0 (`700bb6c`, Kyle: "Release 0.7.0") with gimbal-nix
main = stable = `a93e702`; the package cache was refreshed
(`publish-cache-a93e702.log`).

## What changed for the user

- **Settings → AI & Agents** replaces Settings → Assistant (AG1).
  - **"Use AI and agents"** is the one switch for all of it. Off (a new
    system's default, AG2), the page shows only the switch and "Gimbal
    works the same without AI. Nothing is sent anywhere."; the rest is
    hidden, not greyed out (`screens/1-…`).
  - **On** (`screens/2-…`):
    - **What they may do:** "Help with install scripts" and "Find where
      apps publish updates", each with what it does and what it sends
      (AG3). Turning the main switch on turns them all on (AG2); turning it
      off keeps every choice (AG8);
    - **Search the web:** Never / Ask each time (the default) / Always
      (AG4). For a provider that can't search through Gimbal (every one but
      Claude Code), the row says so and can't be changed;
    - **The assistant:** provider, model, server address, thinking, API key
      and the privacy line, as before.
- **Off is vanilla (D16):** the install-command review no longer says "Turn
  it on in Settings → Assistant"; with AI off it says nothing about AI.
  An imported `.deb`'s page shows no "Ask the assistant".
- **Web search Never** never asks the question; "Always allow" in the
  question sets Always.
- **The settings file** is now Gimbal-wide, `~/.config/gimbal/agents.json`
  (AG6). Gimbal Manager's `~/.config/gimbal-manager/assistant.json` is read
  once, moved over and kept as `assistant.json.old`: its `enabled` is the
  main switch (with every function on), its `web` true is Always and false
  is Ask each time. API keys stay in the keyring, unchanged.
- **Off means off (AG8):** nothing agentic is created, nothing is sent, and
  nothing is read (the page doesn't even look up whether a key is saved).

## How it's built

- **gm-core `agents.rs`:** the registry, `FUNCTIONS` (id, title, what it
  does and sends, whether it uses the web); `AgentSettings` (main switch,
  per-function switches where a missing one is on, `Web`, and the
  assistant's settings flattened in, so the old file parses as is);
  `allowed(id)` (main switch, function, and a provider set up: an
  OpenAI-compatible server needs its address); `web_now()`.
  `assistant::Settings` lost `enabled` and `web`, which moved here.
- **gm-system:** `settings_path()` is the new file; `load_agents` moves the
  old file once; `save_agents`. `load_settings` still reads the assistant's
  part, for the `gm-assistant` example.
- **gm-ui:**
  - `agents_page.rs` (renamed from `assistant_page.rs` with git);
  - `Source::agent_allowed(id)`: the settings say so, and an agent program
    chosen as the assistant is installed. The review's "Ask the
    assistant" and the app page's are built only when it says so, and
    named `agent-…` (`agent-ask-install-scripts`, `agent-privacy`,
    `agent-status`, `agent-suggestions`, `agent-ask-deb-source`);
  - `web_question` follows `web_now()`.
- **`CLAUDE.md`:** the D16 rule now names the registry, `agent_allowed`, the
  `agent-` names and the walk test.

## Checks

- **[observed] `scripts/check.sh` passes** (`check.log`): gm-core 109 (5
  new), gm-system 26 (1 new), gimbald 27, UI 62 (5 new, 1 rewritten), the
  release build and `cargo deny`.
- **The vanilla walk** (`with_ai_off_nothing_agentic_exists_anywhere`, and
  the review in `with_ai_off_the_review_says_nothing_about_it`): with AI
  off it walks every widget in the window (all three tabs, an imported
  `.deb`'s page with an unknown source, the source dialog, the sandbox
  review), skipping Settings → AI & Agents itself, and fails on any
  `agent-` widget, or on any shown text with "assistant" or the word "AI".
  The sidebar's own "AI & Agents" row is allowed (it's how AI is turned
  on).
  - **[observed] It catches a regression:** with the app page's button
    made unconditional for a moment, the walk failed with "agentic widget
    agent-ask-deb-source exists with AI off"; the file was restored.
  - **Found by it:** "AI & Agents" as a group title is markup, so its `&`
    gave a GTK warning; it's escaped now.
- **Other new tests:** one function off removes only its button, and on
  again brings it back; turning AI on turns every function on and keeps
  web search's choice, and off keeps every choice; the old
  `assistant.json` moves once; web search Never asks nothing; the web row
  for a provider that can't search.
- **[observed] The page** on a private Broadway display with the fake
  source, a private D-Bus and scratch folders (`screens/`): off, then on.
  The saved file was `{"enabled": true, "functions": {}, "web": "ask",
  "provider": "anthropic", …}`.
- No model was called.

## Not done, or different from the brief

- **The walk catches** a new feature that names its widgets `agent-…` or
  shows the word "assistant" or "AI". One that does neither and skips the
  registry would get past it; `CLAUDE.md` makes the naming the rule.
- **An API key that isn't saved** still counts as "set up": reading the
  keyring is asynchronous and AG8 forbids reading it while off, so a
  missing key is reported when the assistant is asked, as before.

## Real hardware (Kyle, on the laptop)

1. Settings → AI & Agents with the main switch off: the Store, an install
   command with lines Gimbal can't translate, and an imported `.deb`'s page
   show nothing about AI.
2. Turn it on: the buttons come back, with the provider already set (the
   old `assistant.json` moved over).
