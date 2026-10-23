# ADR 0001 — Restore the Chat Completions wire path

- **Status:** accepted
- **Date:** 24 October 2026
- **Checkpoint:** C0.3
- **Base:** Codex CLI `f970f4be6783428af0d39527102917a5305c71d7`

## Context

Upstream Codex removed the Chat Completions wire path and kept only the Responses
API. `wire_api = "chat"` was rejected at config-load time with a "no longer
supported" error. The Ramya engine must reach NIM (and other OpenAI-compatible
providers) directly: Rules §7 forbids putting a translating gateway in the
engine's request path.

The engine's turn loop, tool dispatch, telemetry and retry handling are already
wire-agnostic: they consume the `ResponseEvent` stream produced by
`codex-api`. Only three things were Responses-specific:

1. `WireApi` had a single variant.
2. The request body was always a Responses payload.
3. The SSE parser only understood Responses event names.

## Decision

Add Chat Completions as a **parallel wire path** that emits the same
`ResponseEvent` stream. Core's turn loop and `map_response_stream` are reused
unchanged; no sandbox, tool, protocol or policy layer is touched.

### Config

- `WireApi::ChatCompletions` is added and serializes as `"chat"`.
  `"chat_completions"` is accepted as a deserialization alias; `Display` emits
  `"chat"`.
- The removal error and its test are deleted.
- The remote thread-config proto is **frozen**: it is a Codex backend contract
  and has no Chat value. Chat providers are local-config only. The test helper
  `proto_wire_api` maps `ChatCompletions` to `Unspecified`, and
  `model_provider_from_proto` still rejects `Unspecified` with a parse error.

### Request mapping (`core/src/chat_completions.rs`)

| Codex prompt | Chat Completions |
| --- | --- |
| `base_instructions.text` | first `system` message |
| `Message{role:"system"\|"developer"}` | `system` message |
| `Message{role:"user"}` | `user` message; inline images become `image_url` parts |
| assistant text + `FunctionCall`/`CustomToolCall` | one assistant message with `content` and `tool_calls` |
| `FunctionCallOutput` / `CustomToolCallOutput` | `role:"tool"` with `tool_call_id` |
| `ToolSpec::Function` | `type:"function"` tool, schema and `strict` passed through |
| `ToolSpec::Freeform` | function tool with a single required `input` string |
| `ToolSpec::Namespace` / `ToolSearch` / `WebSearch` | skipped with a warning (no Chat equivalent) |

Assistant text and tool calls are buffered and flushed as one message because
Chat requires tool calls to be attached to the assistant message that introduced
them. Tool results flush the buffer first. Unsupported history items
(`Reasoning`, `LocalShellCall`, `Compaction`, …) are skipped rather than failing
the request, so a history recorded on the Responses wire can still be replayed.

Freeform tools (`apply_patch`, code mode) are advertised as
`{"input": string}` functions. The names are returned to the caller in a
`HashSet`; the parser converts calls to those names back into
`ResponseItem::CustomToolCall` so freeform handlers receive raw input.

### Streaming mapping (`codex-api/src/sse/chat.rs`)

Chat SSE has no `event:` name and no `type` field. The parser handles:

- `choices[].delta.content` → `OutputItemAdded(Message)` once, then
  `OutputTextDelta` per fragment, then `OutputItemDone(Message)` with the
  assembled text.
- `choices[].delta.tool_calls[]` → fragments are accumulated per `index`; the
  first fragment usually carries `id` and `function.name`, later ones only
  argument fragments. Emitted as `OutputItemDone(FunctionCall)` or
  `OutputItemDone(CustomToolCall)` when the choice reports `finish_reason`.
- `error` inside a chunk → `ApiError::Stream` with the provider message.
- trailing `usage` chunk (`stream_options.include_usage`) → `TokenUsage`
  (`prompt_tokens` → input, `completion_tokens` → output, cached/reasoning
  details when present) attached to `Completed`.
- `data: [DONE]` → `Completed`. A bare EOF is accepted only when a
  `finish_reason` was already seen; otherwise the stream fails with
  "closed before the response completed" so a dropped connection is never
  reported as a finished turn.

Only `choice.index == 0` is consumed. Choice deltas are not interleaved.

### Transport (`codex-api/src/endpoint/chat.rs`, `core/src/client.rs`)

`ChatCompletionsClient` posts to `{base_url}/chat/completions` with
`Accept: text/event-stream`, `stream: true`, and the provider's auth/session
headers. `ChatCompletionsHttpExecutor` mirrors the Responses HTTP executor's
auth-recovery loop, telemetry, interceptors and error mapping, then hands the
stream to the same `map_response_stream` path.

## Alternatives considered

- **A translating gateway in front of NIM.** Rejected: Rules §7 forbids a
  gateway in the engine path, and it adds a hop and a second failure domain.
- **Extending the remote thread-config proto with a Chat value.** Rejected:
  the proto is a server contract the fork does not own; a local-only wire is
  sufficient and keeps the backend surface untouched.
- **Translating Chat into a fake Responses payload and reusing the Responses
  parser.** Rejected: it would fight the stream format (no event names, tool
  calls as JSON fragments) and hide wire bugs behind a translation layer.

## Consequences

- One provider config can now select `wire_api = "chat"`; Responses remains the
  default and its code path is unchanged.
- Both wires share the turn loop, so tool execution, approvals, sandboxing,
  telemetry and retries behave identically.
- Chat-only gaps are explicit and are follow-ups, not silent failures:
  `output_schema` / `response_format`, reasoning deltas, `service_tier`,
  namespaces, hosted web search and client metadata are not sent on this wire.
  Uploaded `file_id` images are dropped with a warning; inline data URLs work.

## Verification

- `codex-api`: 198 lib tests plus 6 new end-to-end tests
  (`codex-api/tests/chat_completions_end_to_end.rs`) covering text streaming,
  tool-call fragment reassembly, freeform→custom conversion, endpoint URL,
  provider errors and truncated streams.
- `codex-core`: 8 mapping tests in `core/src/chat_completions_tests.rs`.
- `model-provider-info`: chat parse, alias parse and round-trip tests.
- A real `codex exec` run against a local mock Chat Completions server streams
  text, executes a tool call and completes after the tool result. Evidence is in
  `PROGRESS.md` §7.
- The full `codex-core --lib` suite is re-run to confirm the Responses path is
  unchanged: 2693 passed, 3 failed, 3 ignored. The three failures are the same
  environment-only ones as the C0.2 baseline (Developer Mode symlinks and the
  V8-blocked code-mode host), and the pass count is exactly +8 (the new mapping
  tests).
