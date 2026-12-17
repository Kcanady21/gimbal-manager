# AI8e: six fixes Kyle found in 0.62.0

Brief: `gimbal-manager-prompts/AI8e-fixes-from-0.62.md` (Dec 17, 2026).
Built Dec 17, 2026 by Claude on `01100f7` (0.62.0's notes). gimbal-nix
part: `9ae08f2` (local, not pushed).

## F1. Ask didn't show with Local AI

**Cause (confirmed).** When Local AI is picked, `ai_tab::refresh` runs at
once, while the model is still empty, so `provider_ready` says no. Then
`load_local_models` saves the director's first model, but nothing redrew
the AI tab. Also, every provider shared one model field.

**Fix.**
- `AgentsPage::on_saved`: every save (`changed()`) runs the AI tab's
  redraw, and that replaces the separate provider and function hooks.
- `AgentSettings.models` (agents.json `"models": {provider-id: model}`):
  each provider keeps its own model, with `model_for` and `keep_model`.
  `assistant.model` stays the current one's, so the director and 0.62.0
  still read it.
- Switching back brings that provider's own model, else its default.
- Local AI keeps a saved model only if it has it. One it has offline shows
  as "NAME (not connected)". Another provider's name is dropped, and the
  first model is picked instead.
- With the director down, the row says "Local AI isn't running. Open
  Local AI to start it." and shows **Open Local AI**. With no models it
  says "No model yet: install one in Local AI.". Ask stays hidden in both
  cases.

## F2. A local or other server: Connect and a model drop-down

- **The director:** `assistant.models {provider, endpoint}`
  (`director/assistant.rs` `models`, in `docs/director.md`).
  - A compatible server is asked at the address as typed, then with `/v1`
    added. The answer says which address answered, and the page saves
    that one.
  - OpenAI and Anthropic are asked through `Endpoints` with their saved key.
  - The key goes only in a header, through curl's standard input.
  - Plain answers: 404 means no list; 401 or 403 is "The server refused
    the key."; "Couldn't reach HOST."; 10 seconds at most.
- **The page:**
  - The address row has an apply button and **Connect**. Typing alone
    doesn't connect.
  - A **Model** drop-down: the provider's default first, a saved model the
    server dropped marked "(not on the server)", and **Other…** last,
    which shows the typed row.
  - A line under the rows: "Connected: N models.", "The server answered,
    but didn't list its models. Type the model's name below.", or the
    error.
  - OpenAI and Anthropic fill the same drop-down when their provider is
    picked, and again after a key is saved. They stay quiet when there's
    no key: the key row already says so.
- **A GTK loop found on the way:** a pick rebuilt the drop-down inside its
  own `selected` signal, and the test hung. The pick is now handled just
  after the signal (`idle_add_local_once`), and the list is rebuilt only
  when its entries changed.

## F3. Load now and Unload show at once

- **The director:**
  - `status.load_step` (`{model, step, other}`), plus one `loading` event
    per step: `queued` (waiting for the model in use to finish an
    answer), `memory`, `unloading` (`other` goes first), `starting`.
  - This replaces the single `loading {model}` event.
- **The page:**
  - On the click, `Parts.pending` is set before anything else. The
    model's button turns into a spinner reading "Loading…" or
    "Unloading…" and can't be pressed. The status row reads "Loading
    NAME…" (or "Unloading NAME…"), with a seconds count after the first
    second and the step in words.
  - "Waiting for X to finish an answer", "Unloading X first", "Checking
    memory…" and "Starting it…".
  - A failed load puts the button back and shows the alert as before.
- **The Ask page:** while a question runs on Local AI, the model's
  `loading` and `loaded` events show as one line: "· Getting NAME ready…
  STEP", then "· NAME is ready".
- **Not done:** engine progress (llama.cpp's load lines, Maya's own
  progress). The adapters' `load` is one blocking call with no progress
  hook, so the page shows the seconds count instead.

## F4. Unload left "Loaded" on the row

**Cause (confirmed).** Two flags from the last scan were still being used:
- the director's `models()` ORed in the scan's `m.loaded`;
- the page's row ORed in its own scan (`page.found`).

Neither was cleared by an unload. Kyle's director answered `loaded: true`
for the Maya model from the scan flag.

**Fix.**
- **Director:** `Director::mark_loaded` corrects the scan's flag after
  each load, unload and outside change.
- **Page:** `local_ai_page::loaded_now` takes the director's answer while
  it runs, and the page's own scan only when it doesn't. The remove
  dialog's "It's loaded now" and its unload use it too.

## F5. Removing a Maya model: what goes, and what Maya's delete leaves

**What was there.** Gimbal already used Maya's own `delete_plan()` and
`delete()`. On Kyle's machine (read Dec 17 with the new bridge,
**nothing deleted**), the plan for `maya-qwen4-fitq-4.0bpw` is:

```json
{"ok": true, "items": [
  {"path": "/home/kyle/Maya-models/Qwen4-35B-A3B", "what": "folder", "bytes": 31097163746},
  {"path": "/home/kyle/.local/share/gimbal-maya/project-maya/maya-qwen4-fitq-4.0bpw.log", "what": "log", "bytes": 4356104},
  {"path": "/home/kyle/Maya-models/refusal-directions/Qwen4-35B-A3B-refusal-direction.gguf", "what": "refusal-direction", "bytes": 8640}],
 "bytes": 31101528490, "gguf": 1, "pack": true, "vision": true, "drafter": null, "shared": [], "kept": []}
```

Before AI8e the plan had only the first item. The dialog showed it as one
line, which read as "the model only".

`gimbal-maya leftovers` on Kyle's machine:
`{"folders": ["/home/kyle/Maya-models"], "items": [], "bytes": 0}`, so
the button doesn't show here.

**The fix.**
- **gimbal-nix `9ae08f2`** (`packages/gimbal-maya`):
  - `delete-plan` and `delete` also take the config's log in the clone,
    and its refusal-direction file (Maya's own `ablate_file()`), while no
    other installed config uses that file.
  - New `leftovers` and `delete-leftover PATH`, using Maya's own
    `leftovers()` and `delete_leftover()`.
  - `checks/maya-recipe.nix` covers:
    - the log;
    - a direction file kept while model b uses it;
    - b's plan then taking it;
    - leftovers and a refused path.

  `nix build .#checks.x86_64-linux.maya-recipe` passes.
- **Gimbal Manager:**
  - `remove::Part` and the plan's `parts`, `item_words`, `also` and
    `whole`.
  - `remove::folder_parts` names a folder's contents one level down: the
    model (folder or file of weights), Maya's prepared copy (`maya-*`),
    its picture reader (`*mmproj*`), and the rest as "other files".
  - Maya's `plan_from` names `log`, `refusal-direction` and `drafter`
    items, and adds "Maya's settings for it and its start script".
  - The heading reads "Delete NAME and everything downloaded with it?".
  - Small sizes read "9 KB", not "0 MB".
- **Files no model uses…** on the Maya engine row, when Maya's list isn't
  empty:
  - a dialog with each item and what it is (folder or file, a copy Maya
    prepared, from Hugging Face), with its size;
  - Delete asks once more;
  - an older gimbal-maya (`unknown command`) shows no button.

## F6. Remove… for engines

- `gm_core::local_ai::library_entry` gives an engine's `apps.json` id:
  - recipes `maya` and `ollama`;
  - nixpkgs `llama-cpp*`, `lmstudio` and `vllm`;
  - the Strata AppImage.
- **Remove…** shows only for an engine with an `apps.json` entry. One
  Gimbal didn't install says where it came from (`outside_words`):
  - "Installed in the system's own settings, not through Gimbal: remove
    it there" for `/run/current-system`, `/nix/store` and `/etc/profiles`;
  - "Installed outside Gimbal (PLACE): remove it the way it was
    installed" for anywhere else.

  On Kyle's desktop both Maya and Ollama are recipes, so both get Remove….
- The dialog (`engine_dialog_lines`) says:
  - the rebuild;
  - which of its models are loaded and will be unloaded first;
  - how many of its own models stay, with their size;
  - "NAME is your default: choose another after this".
  - **Maya only:** "Also delete its N models (SIZE)", off by default. The
    models are deleted first through Maya's own delete, all of them or the
    engine stays.
- The removal is the Library's own `Job::Remove(id)` through
  `apps_page::run_then`. Afterwards the default is cleared if it was this
  engine's, the note says "NAME is removed.", and the page scans again,
  which also asks the director to.

## Tests

- **gimbal-ai**
  - `director::tests::unload_clears_what_the_scan_saw` (F4)
  - the events test now expects `loading memory`, `loading starting`,
    `loaded`; `a_swap_waits_for_the_answer_and_the_doors_close` checks the
    `queued` step (F3)
  - `director::assistant_tests::assistant_models_lists_a_servers_models`
    (F2: with and without `/v1`, the header, OpenAI, Anthropic, 401, no
    list, unreachable)
  - `remove::tests::a_maya_folders_parts_in_words`;
    `engines::maya::tests::the_log_and_the_direction_file_are_named`
    (Kyle's real plan); `engines::maya::tests::leftovers_through_gimbal_maya`
    (F5)
- **gm-core**
  - `agents::tests::each_provider_keeps_its_own_model` (F1)
  - `local_ai::tests::engines_gimbal_installed_have_a_library_entry` (F6)
- **gm-ui** (private headless Mango)
  - F1: `local_ai_shows_ask_once_its_model_arrives`,
    `local_ai_keeps_only_models_it_has`, `local_ai_down_offers_open_local_ai`
  - F2: `connect_lists_a_servers_models`,
    `a_dropped_model_is_marked_and_online_providers_list_too`
  - F3: `load_now_shows_at_once_and_a_failure_puts_it_back`,
    `load_steps_in_words`, `ask_says_local_ai_is_getting_ready`
  - F4: `unload_redraws_the_row_and_the_scan_doesnt_win`
  - F5: `the_maya_dialog_says_what_goes` (Kyle's plan, recorded),
    `removing_a_maya_model_shows_mayas_own_plan` (new heading),
    `maya_files_no_model_uses`
  - F6: `engines_gimbal_installed_can_be_removed`,
    `engines_from_outside_say_where_they_came_from`;
    `local_ai_lists_every_model_and_engine` now expects the outside words
    (its fixture has no Library entry)

## The checks

`scripts/check.sh` on the final tree passes: fmt, clippy `-D warnings`,
and the tests (1,193 passed, 0 failed, 1 ignored) on a private headless
Mango, with no broadwayd left. The release build and `cargo deny` pass
too (advisories, bans, licenses and sources all ok): **all checks
passed**. gimbal-nix: `nix build .#checks.x86_64-linux.maya-recipe`
passes.

## Live checks (Dec 17)

- **F2, against Kyle's Ollama** (listing only: nothing loaded).
  - A scratch director (`target/debug/gimbal-ai serve --port 13421`) ran
    with a scratch home, and a `PATH` holding only curl, so the keyring
    wasn't read.
  - `assistant.models` returned:
    - `127.0.0.1:11434` →
      `{"endpoint": "http://127.0.0.1:11434/v1", "listed": true, "models": ["deepseek-v4.1-flash:cloud"]}`
      (Ollama answers 404 without `/v1`, so the second try is the one that
      found it);
    - `http://127.0.0.1:11434/v1` → the same;
    - `127.0.0.1:9` → "Couldn't reach 127.0.0.1:9."

  Stopped by PID afterwards; only Kyle's own director is on 13300.
- **F5, against Kyle's Maya** (read-only, through the new `models.py` in
  Maya's environment): `delete-plan` and `leftovers`, above. Nothing was
  deleted.
- **F1, F3, F4 and F6** were not run against the real director. That
  would load or unload Kyle's models, or remove an engine. They're covered
  by the UI tests on the fake director and by Kyle's hand checks below.

## Screenshots

From a temporary test on a private headless Mango, removed before
committing. The fake director's answers were used, and for F5 Kyle's
recorded plan in a scratch folder.

![Ask in the sidebar with Local AI](ai8e-shots/01-ask-with-local-ai.png)
![Connect and the model list](ai8e-shots/02-connect-and-models.png)
![Loading, at once](ai8e-shots/03-loading-at-once.png)
![Delete a Maya model: what goes](ai8e-shots/04-maya-remove-dialog.png)
![Remove an engine](ai8e-shots/05-engine-remove-dialog.png)

## Still to check by hand (after updating)

Restart the director first: `systemctl --user restart gimbal-ai`.

1. **F1.** In AI & Agents → Assistant, pick "A Local AI model": Ask
   appears in the sidebar without leaving the page. Switch to Claude Code
   and back: each keeps its own model.
2. **F2.** Pick "A local or other server", type `127.0.0.1:11434`, press
   Connect: the address becomes `http://127.0.0.1:11434/v1` and the Model
   list shows `deepseek-v4.1-flash:cloud`. Other… shows the typed row.
3. **F3.** Local AI → open a model → Load now: the button turns to
   "Loading…" at once, and the status row counts seconds with the step
   under it. Unload says "Unloading…".
4. **F4.** After Unload, the row's "Loaded" goes away without leaving the
   page.
5. **F5.** Remove… on the Maya model shows the folder's parts, its log and
   its refusal-direction file. **Cancel**, unless you mean to delete it.
   This needs the new gimbal-maya (gimbal-nix `9ae08f2`) for the log and
   direction lines.
6. **F6.** Local AI → Engines: Project Maya and Ollama have Remove…. Open
   the dialog and **Cancel**.

## Released (Dec 17, 2026)

Kyle: "Release AI8e". Released as Gimbal Manager 0.63.0: tag `v0.63.0` at
`e114bab` (AI8e `2a860e9`, version bump `e114bab`); `scripts/check.sh`
passed on the tag (1,193 passed, 0 failed, 1 ignored, private headless
Mango). gimbal-nix main = stable = `126e185` (gimbal-maya `9ae08f2`, input
bump and What's new). Kyle's system built with it (not switched), with the
new gimbal-maya. Package cache gimbal-cache `3bfcb43` (14 paths, verified).

After `gimbal update`: restart the director (`systemctl --user restart
gimbal-ai`). "Still to check by hand" above is the hand-test list.
