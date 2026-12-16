# ADR 0019 — MCP servers as agent tools

**Version:** 1.0
**Date:** 16 December 2026
**Status:** Accepted (owner direction: Claude Code features, MCP management)
**Owner:** Suyash

## Context

MCP is how users plug tools into Claude Code, Codex, Cursor and Claude Desktop, and they share
one configuration shape (`mcpServers`). The fork's `codex-rmcp-client` is bound to Codex
internals (its API crate, exec-server, keyring, network proxy); using it would pull the fork
into the seam-kernel crates.

## Decision

- **`ram-agent::external::ExternalTools`.** A small trait for tools served outside the
  dispatcher: `schemas()` (async, once per turn, so sources connect lazily), `handles(name)` and
  `call(name, arguments)`. The loop treats these calls like its own: policy with class `Mcp`
  (`PolicyRequest::new(..., ToolClass::Mcp)`), the checkpoint before the turn's first change, a
  durable `tool.started` before the call, a 120 s timeout, results logged in call order. Calls
  in one step run concurrently.
- **`ram-mcp`**, on the `rmcp` SDK the workspace already pins (no new download). Configuration
  in the common shape, `{"mcpServers": {"name": {"command", "args", "env"}}}`, from
  `<workspace>/.ramharness/mcp.json` and `<workspace>/.mcp.json` (read only when the workspace is
  trusted: a project file that starts programs is executable project configuration, ADR 0010)
  and `~/.ramharness/mcp.json`; the first definition of a name wins. Servers start on the first
  turn, in parallel, each within 30 s; one that fails is reported on stderr and left out. Tools
  are offered as `mcp__<server>__<tool>`, cut to 64 characters. On Windows, `npx`-style `.cmd`
  shims are found through `PATHEXT`. Servers stop when the session's agent is dropped.
- MCP server processes run outside the tool sandbox, as in Claude Code and Codex: the user
  chose to install them. Their calls still pass the permission policy.

## Evidence

Unit tests: configuration precedence, trust gating, skipped entries (HTTP, bad names), tool-name
rules. Integration test `tools_are_listed_called_and_errors_reported` against a stdio server
written without an SDK (`tests/fixtures/notes_server.py`): tools listed, a call answered, an
`isError` result returned as a failed call, an unknown tool refused, and a server whose program
does not exist skipped without failing the others.

Live (16 December 2026), workspace `.mcp.json` with the notes server, prompt "What is the
release code of project alpha?", whose answer exists only in the server:

| Model | MCP call | Answer |
| --- | --- | --- |
| NIM `qwen/qwen4-35b-a3b` | `mcp__notes__lookup_code {"project":"alpha"}` | `ALPHA-7731` |
| raminfer Qwen3.5-2B Q8_0 | `mcp__notes__lookup_code {"project":"alpha"}` | `The release code of project alpha is ALPHA-7731.` |

No server process was left running after either session.

## Open

- HTTP (streamable) MCP servers and OAuth.
- Resources and prompts; `ramharness mcp list/add/remove`; per-server tool allow-lists.
- A deferred tool list when servers offer many tools (search, then load), as Claude Code does.
