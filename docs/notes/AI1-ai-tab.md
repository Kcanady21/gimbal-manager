# AI1: AI moves to its own tab

**Released Dec 13, 2026 as 0.50.0** (Kyle: "Release AI1 + AI2"): tag `v0.50.0`
at `06a0891` ("Release 0.50.0" on `0f21fac` AI2 + AI3, on `12263bc` AI1);
check.sh passed on the release commit (878 tests). gimbal-nix
main=stable=`1eb0946` (with `b2ddd20`, Part B's `gimbal-maya models|delete-plan|delete`);
Kyle's system built with `gimbal-manager-0.50.0` and that gimbal-maya; cache
gimbal-cache `e63c4ae` (14 paths, verified). Built Dec 12 (Kyle: "Build AI1, then AI2"). Brief:
`../gimbal-manager-prompts/AI1-ai-tab.md`; plan `SCOPE-AI.md` (AI-D1, AI-D2).

## What changed

- **A fourth tab, AI**, after Settings, Store and Library (`ai_tab.rs`,
  `AiTab` with the tab's root and the `AgentsPage`). Its content is the AI &
  Agents page, unchanged: the same groups, widgets, `agent-` names and
  `agents.json`. AI2 adds Local AI in `ai_tab.rs` without touching
  `window.rs` again. `Ui` keeps `agents` (the page) and gains `ai`.
- **Icon:** `star-new-symbolic` from adwaita-icon-theme 51, the theme Gimbal
  ships (`/run/current-system/sw/share/icons/Adwaita`; nothing AI-named is in
  it). Kyle may pick another at review.
- **Settings sidebar:** the AI & Agents row, its page and its entry in the
  page list are gone; Settings still opens on Wi-Fi.
- **Search:** the `agents` entry moved from Settings' pages to the tabs list
  (`settings_search::TABS`, tag `ai`), like the Library's. "assistant",
  "agents", "claude", "AI & Agents" give the one result **AI & Agents**;
  Enter or a click switches to the AI tab. A tab's result icon is now read
  from the tab itself (the Library's and the AI tab's), not hard-coded.
  "ai" alone also finds Wi-Fi, because "airplane" (one of Wi-Fi's words)
  starts with it; AI & Agents comes first. That was already so before the
  move, so it isn't changed here.
- **The `connect_row_selected` fallback:** `git log -L` shows it came from
  the old if/else chain that picked each row's page, whose final `else` was
  the AI & Agents page. Settings search (`28b731b`) turned the chain into a
  lookup and kept that `else` as `.or(page_for(&by_page, "agents"))`. The
  only case it still served was "no row selected" (the selection cleared),
  where it showed AI & Agents for no reason. Now nothing changes then: the
  page stays.
- **`--ai`** opens the window on the AI tab on a fresh start, and through
  the new `app.ai` action in a Gimbal Manager that's already open. It's taken
  out of the arguments before GApplication sees them. The action is made by
  `add_ai_action`, so the test can give it the test window.
- **Welcome:** `show_agents` is now `show_ai`; turning AI on at the end of
  the walk-through opens the AI tab. Its line says "… The AI tab in Gimbal
  Manager."
- **D16 checks:** `assert_vanilla` skips the AI tab's content. It lets
  **AI** through only inside the header's view switcher, and **AI & Agents**
  only inside the search results. `with_ai_off_nothing_agentic_exists_anywhere`
  still walks Settings, Store and Library.
- `CLAUDE.md`'s D16 rule, the module comments (`main.rs`, `window.rs`,
  `agents_page.rs`) and the layout say "the AI tab".

## Tests

New or changed (gm-ui): `with_ai_off_the_ai_tab_shows_only_the_switch` (the
heading, the switch and its line only; no `agent-` widget shown),
`ai_is_a_tab_not_a_settings_page`, `searching_for_the_assistant_opens_the_ai_tab`
(one result, the tab's icon, Enter and a click), `the_ai_flag_and_action_open_the_ai_tab`,
`the_welcome_turning_ai_on_ends_on_the_ai_tab`,
`the_window_has_settings_store_library_and_ai_tabs` (was three tabs).
gm-core: `ai_and_agents_is_only_its_page` (no setting of the page is listed;
found by name only; it's a tab). The agents-page tests pass unchanged.

`scripts/check.sh`: fmt, clippy `-D warnings` and the tests passed on a
private headless Mango (815 tests, 0 failed; `headless.sh: private headless
Mango`, no `gtk4-broadwayd` left). The first run caught the old three-tab
test (fixed above). The second run's release build failed only because
AI2's unfinished `crates/gimbal-ai` was in the folder at that moment. With it
moved aside, `cargo fmt --check`, `cargo build --workspace --release` and
`cargo deny check` (advisories, bans, licenses, sources ok) passed on this
commit's tree. The search-scroll flake didn't show.

## Screenshots (private Broadway display, release build, scratch XDG dirs)

- `AI1-ai-tab/ai-tab-off.jpg`: `gimbal-manager --ai` with AI off: four tabs,
  and on the AI tab only the heading, the switch and its line.
- `AI1-ai-tab/ai-tab-on.jpg`: after turning the switch on: the same groups
  as before the move. Broadway then hit its known `broadway-output.c:458`
  abort, which took the app with it. `agents.json` had saved
  `"enabled": true`.

## Kyle's checks after release

Open Gimbal Manager: four tabs. Turn AI off and on from the AI tab. Run
`gimbal-manager --ai`, and again with Gimbal Manager already open.
