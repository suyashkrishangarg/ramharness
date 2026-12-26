# ramharness compared with other agent harnesses

**Date:** 19 December 2026.

**How this was made:**
- The ramharness column comes from the code and its tests at this date. The feature list and the
  evidence for each row are in the [parity audit](parity-audit.md).
- The other columns come from each project's public documentation and announcements; the sources
  are at the end. These projects ship often. Check their documentation before you rely on a cell.
- "—" means we found no such feature in their public docs. It does not prove the feature is
  absent.

## Summary

| | ramharness | Claude Code | Codex CLI | Gemini CLI | OpenCode |
|---|---|---|---|---|---|
| **Models** | Any OpenAI-compatible API: NVIDIA NIM, Gemini, OpenAI, OpenRouter, Ollama, raminfer (local) | Claude models | OpenAI models, plus other providers by configuration | Gemini models | 75+ providers, local models |
| **Routing between models** | Fallback chains, escalation to a stronger model, a separate summarizer model, per-model variants | Model switching, a fallback model, subagents on other Claude models | Provider configuration | — | Per-agent model choice |
| **Sandbox for every command** | Yes, unless you choose full access, on Windows 11 (MXC), Linux (bubblewrap) and macOS (Seatbelt); not yet on Windows 10 | Opt-in sandbox; not on native Windows | Yes | Yes, container or Seatbelt | — |
| **Permission modes and rules** | Read-only, workspace-write, full access; Claude Code's rule syntax | Yes | Approval modes | Yes | Yes |
| **Durable, replayable session log** | Every model input and event logged; `log --full` replays it | Session transcripts | Session files | Session files | Sessions on disk |
| **Crash recovery** | Marks interrupted work, reaps orphaned processes, never re-runs a tool | Resume | Resume | Resume | — |
| **Checkpoints and rewind** | Shadow git snapshot before each turn's first change; `rewind` | Yes | — | Checkpoints | `/undo`, `/redo` |
| **Subagents** | `task`, custom agents in `.claude/agents` format | Yes | Yes | Yes | Yes |
| **Agent teams** | Teammates with a shared task list and messages | Yes | — | — | — |
| **Hooks** | 34 events, 5 handler types, Claude Code's format | 35 events | Some events | About a dozen events | Plugins |
| **Skills, plugins, slash commands** | Claude Code's formats, read as is | Yes | Skills | Extensions | Commands, plugins |
| **MCP** | stdio and HTTP, OAuth sign-in, resources, elicitation | Yes | Yes | Yes | Yes |
| **Language servers** | `lsp` tool and diagnostics after edits | Yes | — | — | Yes |
| **Plan mode** | Yes | Yes | — | Yes | Plan agent |
| **Background commands and live output** | `run_in_background`, `monitor` | Yes | — | — | — |
| **Scheduled prompts** | `cron_create`, kept across restarts | Yes | — | — | — |
| **Steering a running turn** | Yes (`session/steer`, Enter in `chat`) | Yes | — | — | — |
| **Computer use (desktop)** | Windows | Yes, in its desktop app | — | — | — |
| **Self-improvement loop** | Harness variants and `evolve` in the Harness Lab | — | — | — | — |
| **Local retrieval index** | Hybrid BM25 and vector (`index`) | — | — | — | — |
| **Interfaces** | Desktop app (Tauri 2, Windows installer), Terminal UI (`chat`), VS Code extension, headless CLI, JSON-RPC server (stdio, pipe, TCP, HTTP+SSE, WebSocket), Python and TypeScript SDKs | Terminal, IDE extensions, desktop and web apps | Terminal, IDE extension, cloud | Terminal, IDE | Terminal, desktop, IDE |
| **License** | Apache-2.0 | Proprietary | Apache-2.0 | Apache-2.0 | MIT |

## Where ramharness is stronger

- **One harness for local and cloud models.** The same tools, hooks and skills work with a local
  model on raminfer and with any cloud model. Routing moves a turn to another model when the
  first one fails, or to a stronger one when a turn struggles. Each model can get its own tuned
  prompt and tool set (a variant).
- **Safety by default.** Shell commands run in an OS sandbox, on Windows as well, unless you
  choose full access. The
  commands have no network until you allow it. Pages and search results are marked untrusted, so the model
  treats them as data.
- **Nothing is lost.** Every model call and tool result is written to a durable log before
  anything runs. After a crash, the session resumes without re-running a turn or a tool.
- **Built to be measured.** The same tasks, on the same model, go through ramharness, OpenCode and
  Claude Code. `evolve` improves a variant and keeps it only if its score goes up.
- **More done with fewer tokens.** On 16 real bugs nobody had tuned on, with one model for all: 15 solved with 14.6 M tokens,
  OpenCode 12 with 18.6 M, Claude Code 12 with 25.5 M. The [benchmarks page](benchmarks.md) has every number, and where
  ramharness does not lead.
- **An earlier result that went the other way.** On the Aider polyglot Python set (34 exercises, tests hidden, Nemotron 3.5 Super VL 120B), ramharness passed 10 and OpenCode 13 in one run each, within run-to-run noise; ramharness took 77 s per task and OpenCode 215 s. See [harness/polyglot](../harness/polyglot/README.md).
- **Compatible with Claude Code's ecosystem.** It reads Claude Code's settings, permission rules,
  hooks, skills, plugins, slash commands, output styles, custom agents and `.lsp.json` as they
  are. A project set up for Claude Code works without changes.

## Where others are stronger today

- **Interfaces.** Claude Code and others also have JetBrains plugins and web apps. ramharness
  has a terminal UI, a desktop app, a VS Code extension, a server and SDKs, but no
  JetBrains plugin or web app. Its VS Code extension has selection context, a diff view and
  undo for each turn, but it does not yet let you accept or reject an edit before it is made.
- **Polish and scale of use.** The others have far more users, so their edge cases are better
  known.
- **Computer use on GNOME and KDE with Wayland.** ramharness controls the desktop on Windows, macOS,
  Linux with X11, and Wayland with Sway, Hyprland and other wlroots desktops, not on those two.
- **Hosted features.** Cloud sessions, remote control from a phone, and team sharing need a
  hosted service, which ramharness does not have.

## Sources

- Claude Code: the official documentation at <https://code.claude.com/docs>.
- Codex CLI: [features](https://developers.openai.com/codex/cli/features.md),
  [changelog](https://learn.chatgpt.com/codex/changelog),
  [Codex CLI in 2026](https://codex.danielvaughan.com/2026/03/27/codex-cli-in-2026-whats-new/).
- Gemini CLI: [subagents](https://developers.googleblog.com/subagents-have-arrived-in-gemini-cli/),
  [hooks](https://developers.googleblog.com/tailor-gemini-cli-to-your-workflow-with-hooks/),
  [extensions](https://www.infoq.com/news/2025/10/gemini-cli-extensions),
  [subagent docs](https://geminicli.com/docs/core/subagents/).
- OpenCode: [providers](https://opencode.ai/docs/en/providers/),
  [what is OpenCode](https://www.datacamp.com/blog/what-is-opencode),
  [InfoQ](https://www.infoq.com/news/2026/02/opencode-coding-agent).
- The wider landscape, including Freehand's single-tool result: [harness landscape,
  December 2026](research/harness-landscape-2026-12.md).
