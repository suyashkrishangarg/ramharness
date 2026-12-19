---
title: "Desktop app gotchas: serve needs --trust-workspace, Tauri confirm() does not block, transcript items mutate in place"
author: Suyashkrishangarg
date: 2026-12-19
branch: main
cost: { minutes: 100, tokens: 871149 }
id: l-bbcd353d
scope: repo
status: active
src: agent
touches:
  - desktop/src-tauri/src/lib.rs
  - desktop/src/lib/bridge.ts
  - desktop/src/lib/transcript.ts
  - desktop/src/lib/engine.ts
  - desktop/src/lib/settings.ts
  - desktop/src/lib/store.ts
  - desktop/src/lib/markdown.ts
  - desktop/src/components/icons.tsx
  - desktop/src/styles.css
  - desktop/src/components/common.tsx
---

## Decided
- `ramharness serve` leaves project trust Unknown, so every exec/hook/plugin/MCP call is denied ("need an explicit trust decision"). `run` and `chat` trust their folder implicitly. Added opt-in `serve --trust-workspace` (engine/crates/ram-cli/src/main.rs, test serve_runs_workspace_shell_only_with_trust_workspace). The desktop asks once per folder (TrustCard in desktop/src/components/ChatView.tsx, Project.trusted in store.ts) and passes the flag only for trusted folders.
- The generative-UI prompt (~37k chars) is over Windows' 32,767-char command line, hence `--append-system-prompt-file`.

## Tried and ruled out
- `window.confirm()` in the Tauri 2 webview returns without waiting, so Delete chat / Undo ran before the user answered. Use `confirmAction()` in desktop/src/components/common.tsx (dialog plugin `ask`).

## Watch out
- desktop/src/lib/transcript.ts mutates tool items in place; never wrap rows in React.memo keyed on the item (ToolRow was memoized and spinners never stopped).
- Events reach a client twice (prompt stream and attach broadcast) and can arrive out of order: dedupe by seq set, not max seq.
- item_id "msg-1" repeats every turn: key assistant items by turn+item.
- The engine appends "[meter] step …" lines to tool output for the model; the UI strips them. Most `context.note` sources are harness→model text; only team/monitor/jobs (and steer) are shown.
