# ramharness: Technical Specification

> **Revision note (23 October 2026):** This document is the functional baseline, not the current architecture. The architecture, provider and sandbox choices are in **ramharness — Specification v0.2**; the phase plan is in **ramharness — Development Plan v3**; the rationale is in **ramharness — Research & Decisions**. This baseline remains normative for detailed event kinds, tool behavior, context rules, protocol methods and security controls where v0.2 does not contradict it.

**Working codename:** ramharness (binary `ram`, crate prefix `ram-`). Rename freely. **Version:** 0.1, build-kickoff draft. **Date:** 22 Oct 2026. **Conventions:** MUST, SHOULD and MAY follow RFC 2119. (Proposed) marks design intent still to be validated. (Open) marks a decision needed, collected in Appendix E.

## 0. Purpose, goals, non-goals

### 0.1 Purpose

ramharness is a model-agnostic agent engine (a harness): the runtime that turns any LLM API into a capable, safe, observable agent that reads and edits code, runs commands, browses, uses external tools, delegates to subagents and runs for hours. It is a headless library and daemon. Every product surface (terminal UI, desktop app, IDE, CI job, cloud agent) is a thin client over one protocol.

### 0.2 Goals

| ID | Goal | Meaning |
| --- | --- | --- |
| G1 | Quality | Highest task success for any given model, proven on public benchmarks and a private eval suite |
| G2 | Speed and lightness | Native single binary, millisecond start, small memory, cheap parallel subagents |
| G3 | Universality | Any hosted or local model through a provider layer with per-model profiles |
| G4 | Superset | Everything Claude Code, Codex CLI, Grok Build and DeepSeek Harness ship, plus the advanced features in section 11 |
| G5 | Trust | Safe by default, local-first, no silent uploads, auditable |
| G6 | Extensibility | Standards-first (MCP, ACP, AGENTS.md, SKILL.md); out-of-process or WASM extensions |
| G7 | Reproducibility | Full event log, deterministic replay, eval-from-trace |

### 0.3 Non-goals

- Training or hosting models.
- Building an IDE.
- Defending against a hostile local root user.
- Windows parity at launch: macOS and Linux first, Windows in milestone M6.

### 0.4 Competitive baseline

From public docs and press coverage as of Oct 2026. Re-verify against the repositories before each milestone; these products ship monthly.

| Product | Implementation | Features we must match |
| --- | --- | --- |
| Claude Code | Closed source | Memory files, skills, subagents, hooks, plugins and marketplaces, MCP, checkpoints and rewind, permission modes, sandboxing, managed enterprise settings, headless mode, IDE integrations |
| Codex CLI | Rust, Apache-2.0 | Multi-tier OS sandbox (Seatbelt, Landlock, bubblewrap), AGENTS.md, MCP client and server, subagents (built-in default, worker, explorer plus TOML-defined), goal mode, plugins and marketplace, Python SDK |
| Grok Build | Rust, Apache-2.0 | Plan mode, parallel subagents in git worktrees, /goal mode, headless streaming JSON, ACP, AGENTS.md, plugins, hooks, skills, MCP |
| DeepSeek Harness | TypeScript (Cordis), MIT | Everything-is-a-plugin runtime, append-only trace of all model inputs and outputs, local web UI, headless profile, multi-agent orchestration |
| Open Interpreter | Rust | 100+ providers, tuned for open-weight and low-cost models |

### 0.5 Release gates

| Metric | Target | Method |
| --- | --- | --- |
| Cold start to usable TUI prompt | p50 under 40 ms, p99 under 100 ms | hyperfine, no network |
| Idle memory, one session, no MCP | under 35 MB RSS | CI memory probe |
| 8 concurrent subagents | under 150 MB RSS engine total, excluding child processes | soak test |
| Engine overhead per turn (non-network) | under 5 ms p50 | tracing spans |
| Built-in tool dispatch overhead | under 1 ms p50 | criterion |
| Binary size | under 25 MB stripped | CI check |
| Event log throughput | over 50k events/s sustained | criterion |
| Benchmark vs competitor harness with the same model | At or above parity on a SWE-bench Verified subset and Terminal-Bench by M4; margin target set after the M1 baseline | `ram-eval` |
| Context quality | Post-compaction success drop of 2 points or less on the Context-Torture suite | `ram-eval` |
| Security | 0 sandbox escapes in the red-team suite; at least 95% of prompt-injection suite cases blocked or gated | `ram-eval` |
| Reliability | At least 99.9% crash-free sessions; 100% resume success in chaos tests | chaos CI |

### 0.6 Design principles

1. **Event-sourced everything.** State is a fold over an append-only log.
2. **Headless core, thin clients.** No UI logic in the engine.
3. **One choke point.** Every action from any source passes the same tool dispatch pipeline, where policy, hooks, sandbox and logging live.
4. **Cache-stable prompts.** The prompt prefix is never mutated mid-session.
5. **Progressive disclosure.** Load detail only when the model asks for it.
6. **Standards first.** Adopt MCP, ACP, AGENTS.md, SKILL.md and OpenTelemetry before inventing formats.
7. **Out-of-process by default.** In-process extension only through WASM.
8. **Measure before tuning.** Every heuristic ships with an eval that justifies it.
9. **Fail closed on security, fail open on UX.**
10. **No surprises.** No telemetry or uploads without explicit opt-in; every network egress is recorded.

---

## 1. Architecture

### 1.1 Layers

```
 Clients:  TUI | Desktop | IDE (ACP) | Web | CI / SDK | MCP client
              \     |        |        |       |       /
   ======== Protocol: JSON-RPC 2.0 over stdio / UDS / WS / HTTP+SSE ========
                         ram-server (daemon or in-process)
   +---------------------- Session Manager --------------------------+
   | Session actor (one per session and per subagent)                |
   |   Turn engine (state machine)     Context engine                |
   |   Tool dispatcher (pipeline)      Event log + blob store        |
   |   Approval manager                Hook runner                   |
   +-----------------------------------------------------------------+
     Providers   Built-in tools   MCP client   Extensions (skills, plugins, forge)
     Policy      Sandbox          Index + LSP  Scheduler and triggers
```

### 1.2 Process model

| Mode | Description |
| --- | --- |
| A. In-process | Client links `ram-engine` as a library (desktop app via Tauri, single-session CLI). Lowest latency. |
| B. Daemon | `ram serve`: multi-session, multi-client, Unix socket by default (`$XDG_RUNTIME_DIR/ram.sock`, mode 0600), optional TCP/WS with token auth. The CLI auto-attaches or auto-spawns it, like a language server (`engine.autostart`). |
| C. Remote | Same daemon on a remote host or container. Clients connect over WS with TLS plus token or mTLS; SSH tunnel is the recommended default. |

Child processes (sandboxed commands, MCP stdio servers, hook scripts, plugin processes, browser) are owned by a `Supervisor` that tracks process groups (Unix) and job objects (Windows), enforces timeouts and kills the whole tree on cancel. A pidfile registry lets crash recovery reap orphans.

### 1.3 Concurrency model

- Tokio multi-thread runtime, worker threads = min(cores, 8). A separate blocking pool runs filesystem scans, regex and tree-sitter work.
- **One actor per session**, the only writer to that session's log. Inputs arrive on a bounded `mpsc` channel of `SessionCmd`; outputs leave on a broadcast of events with per-subscriber cursors. A slow subscriber is dropped and must resync from the log; it never blocks the actor.
- **Structured concurrency:** a `JoinSet` per turn and a `CancellationToken` tree: engine > session > turn > tool call > child process. Cancelling a parent cancels all descendants and kills process groups.
- Streaming deltas are coalesced to at most 60 Hz per subscriber.
- No `unwrap` or `expect` outside tests (clippy-enforced). Release builds use `panic = abort` with a panic hook that flushes the log first.

### 1.4 Workspace layout

| Crate | Responsibility | Key dependencies |
| --- | --- | --- |
| `ram-protocol` | Wire types (Op, Event, Error), JSON-RPC framing, schema export | serde, schemars |
| `ram-events` | Event envelope, segment log, blob store, snapshots, SQLite index | rusqlite, zstd, blake3 |
| `ram-core` | Session actor, turn engine, state machines, approvals | tokio |
| `ram-model` | Provider trait, message types, adapters, profiles, router | reqwest, eventsource-stream |
| `ram-context` | Token accounting, prompt layout, compaction, reducers, memory | tokenizer crates |
| `ram-tools` | Tool trait, registry, scheduler, built-in tools |  |
| `ram-edit` | Pure match, diff and patch algorithms (fuzz-tested) | similar, diffy |
| `ram-shell` | Shell parsing and classification, PTY sessions, job control | tree-sitter-bash, portable-pty |
| `ram-policy` | Rules, modes, evaluators, taint tracking | globset |
| `ram-sandbox` | Per-OS isolation backends, egress proxy | landlock, seccompiler, hyper |
| `ram-mcp` | MCP client and server | rmcp |
| `ram-ext` | Skills, subagent definitions, hooks, commands, plugins, forge, code mode | wasmtime, rquickjs |
| `ram-index` | Repo map, symbol graph, BM25 index, LSP manager | tree-sitter, tantivy, ignore |
| `ram-browser` | Browser automation over CDP | chromiumoxide or raw CDP |
| `ram-git` | Git operations, worktrees, shadow-repo checkpoints | gix, git CLI fallback |
| `ram-server` | Transports, auth, multiplexing | axum, tokio-tungstenite |
| `ram-cli` | TUI and headless mode | ratatui, crossterm, clap |
| `ram-eval` | Benchmark runners, trace replay, graders |  |
| `ram-sdk-ts`, `ram-sdk-py` | Generated clients |  |
| `ram-test-support` | Fake providers, cassettes, fixtures |  |

**Dependency rules.** `ram-protocol` is a leaf that everything may depend on. `ram-core` depends on traits, not implementations. Sandbox, browser, index and each provider adapter sit behind cargo features. `ram-core` MUST compile and pass its tests with all optional features off.

### 1.5 Directory layout

**User scope** (`~/.ram/`, XDG-aware): `config.toml`, `profiles/` (model profiles), `agents/`, `skills/`, `commands/`, `plugins/`, `tools/` (forged tools), `memory/`, `sessions/` (log segments plus `index.db`), `blobs/`, `shadow/` (checkpoint repos), `cache/`, `logs/`.

**Project scope** (`.ram/`): `config.toml` (shared), `config.local.toml` (gitignored), `agents/`, `skills/`, `commands/`, `rules/`, `tools/`, `hooks/`, `plugins.lock`.

**Compatibility discovery** (read-only, toggle with `compat = ['claude', 'codex', 'agents']`): `AGENTS.md` at all levels, `CLAUDE.md` as an alias, `.claude/skills`, `.claude/agents`, `.claude/commands`, `.agents/skills`. Users keep existing setups when they switch.

### 1.6 Configuration

**Layers, highest precedence first:** (1) managed policy, root-owned and not overridable; (2) CLI flags and env; (3) project-local; (4) project; (5) user; (6) built-in defaults.

**Merge rules:** scalars override; tables deep-merge; arrays append-unique unless the key carries a `replace` marker. Permission rules from all layers are concatenated and evaluated with deny over ask over allow; a managed deny is absolute.

**Format:** TOML, with a published JSON Schema and `ram config check`. A file watcher hot-reloads config, applied only at the next turn boundary so the cached prompt prefix is never disturbed mid-turn.

```toml
[engine]
autostart = true
log_fsync = 'turn'          # never, turn, event
telemetry = 'off'           # off, local, otlp (default off)

[models]
default    = 'provider-a/model-x'
planner    = 'provider-a/model-big'
explorer   = 'provider-b/model-fast'
summarizer = 'provider-b/model-fast'

[permissions]
mode  = 'ask'               # plan, ask, auto-edit, auto, locked
allow = ['read(**)', 'bash(git status)', 'bash(cargo test*)']
ask   = ['edit(**)', 'bash(*)']
deny  = ['read(~/.ssh/**)', 'bash(rm -rf *)', 'net(*.internal.corp)']

[sandbox]
backend     = 'auto'        # auto, seatbelt, landlock, bwrap, winjob, container, none
network     = 'proxy'       # off, proxy, on
write_roots = ['.']
```

---

## 2. Protocol (`ram-protocol`)

### 2.1 Principles

The Rust types are the single source of truth. JSON Schema, TypeScript and Python types are generated from them (schemars, ts-rs) and checked in CI for drift. `protocol_version` is semver: additive changes within a major version; unknown fields MUST be ignored; clients MUST skip unknown event kinds.

### 2.2 Transports

All transports carry identical JSON-RPC 2.0 messages.

| Transport | Framing | Use |
| --- | --- | --- |
| stdio | NDJSON, one message per line | Embedding, ACP adapter, subprocess clients |
| Unix socket / Windows named pipe | NDJSON | Default local daemon (permissions 0600) |
| WebSocket | Text frames, permessage-deflate | Desktop, web UI, remote. Token via subprotocol header; TLS required off loopback |
| HTTP + SSE | `POST /rpc` for requests; `GET /events?session=ID&after=SEQ` for events | Browsers, proxies, serverless |

### 2.3 Handshake and capabilities

`initialize` carries `protocol_version`, `client_info` and client capabilities: can render diffs, can answer approvals, supports images, and **delegation capabilities** `fs` (client serves file reads and accepts writes, so an IDE can expose unsaved buffers) and `terminal` (client runs commands in its own terminal). The reply returns `server_info`, server capabilities, model list, feature flags and session defaults.

### 2.4 Methods (client to engine)

| Group | Methods |
| --- | --- |
| Session | `session/new`, `resume`, `fork`, `list`, `archive`, `delete`, `rewind` (to seq or checkpoint, optional file restore), `export` |
| Turn | `turn/submit` (content blocks, per-turn overrides for model, effort, mode and tool filters, and `queue_policy` of `steer` or `after`), `turn/interrupt` |
| Approval | `approval/respond` (allow once, allow for session, allow always as a rule, deny with reason, or edited arguments), `elicit/respond` |
| Config and models | `config/get`, `config/set`, `config/schema`, `models/list`, `models/set` |
| Tools | `tools/list`, `tools/enable`, `tools/disable` |
| MCP | `mcp/list`, `add`, `remove`, `auth`, `reload` |
| Extensions | `skills/list`, `agents/list`, `commands/list`, `plugins/list`, `install`, `remove`, `update` |
| Memory | `memory/get`, `memory/put` |
| Checkpoints | `checkpoint/create`, `list`, `diff`, `restore` |
| Subagents | `agents/running`, `agents/send`, `agents/stop` |
| Context | `context/inspect`, `context/compact` |
| Events | `events/subscribe` (with `after` cursor), `events/unsubscribe` |
| Admin | `status/health`, `shutdown` |

### 2.5 Events (engine to client)

Notification `event` carrying the envelope from section 3.1. Clients render from events and never from private engine state.

### 2.6 Approval flow

The engine sends a JSON-RPC **request** `approval/request` and waits. Payload: tool, argument preview, risk class and reasons, a diff when applicable, suggested rules to persist, and any taint labels (section 9.5). With several clients attached, the first response wins and the others receive `approval/resolved`. Headless default is deny after a configurable timeout.

### 2.7 Errors

| Category | Notes |
| --- | --- |
| ProtocolError | Malformed request, unknown method, version mismatch |
| AuthError | Bad token, expired credentials |
| ProviderError | Carries `kind` (rate\_limit, overloaded, context\_length, invalid\_request, auth, network, content\_filter) and `retryable` |
| ToolError | Tool failed; model-visible message plus structured detail |
| PolicyDenied | Rule id and reason included |
| SandboxViolation | Operation blocked by the OS sandbox |
| Cancelled | User or parent cancelled |
| BudgetExceeded | Token, cost, step or time budget hit |
| Internal | Bug; always logged with a trace id |

### 2.8 Backpressure and resumption

Every event has a per-session `seq`. Clients store the last seq and reconnect with `events/subscribe after=seq`; the engine replays from the log, or sends a snapshot if the range is beyond retention. Each subscriber has a queue of 1024 events. On overflow the subscriber is marked `lagged` and must resync.

### 2.9 Examples

```json
{"jsonrpc":"2.0","id":7,"method":"turn/submit","params":{"session":"s_01","input":[{"type":"text","text":"fix the failing test"}],"overrides":{"effort":"high"}}}
```

```json
{"jsonrpc":"2.0","method":"event","params":{"session":"s_01","seq":412,"ts":1761123456789000,"agent":"main","kind":"ToolCallProposed","data":{"id":"c_9","name":"edit","args":{"path":"src/lib.rs"}}}}
```

### 2.10 Adapters

- **ACP adapter** (`ram acp`): speaks the Agent Client Protocol over stdio and maps it to the methods above, so ACP-capable editors can host the engine.
- **MCP server mode** (`ram mcp-serve`): exposes the engine as MCP tools (`run_agent`, `list_sessions`, `get_result`) so other agents can delegate to it.
- **Responses facade** (Proposed): an OpenAI-Responses-compatible HTTP endpoint that runs the whole agent behind a single model call, for tools that only speak that API.

---

## 3. Sessions, events and storage

### 3.1 Event envelope

```rust
pub struct EventEnvelope {
    pub session: SessionId,
    pub seq: u64,                  // monotonic per session
    pub ts: i64,                   // unix microseconds
    pub agent: AgentId,            // main agent or subagent
    pub turn: Option<TurnId>,
    pub parent: Option<EventId>,   // causal link: result -> call, subagent -> spawn
    pub kind: EventKind,
    pub blobs: Vec<BlobRef>,       // large payloads stored out of line
}
```

### 3.2 Event kinds (v1)

| Category | Kinds |
| --- | --- |
| Session | SessionStarted, SessionConfigChanged, SessionForked, SessionRewound, SessionEnded |
| Input | UserMessage, SteeringMessage, SystemNotice, AttachmentAdded |
| Model | ModelRequestSent (hash, model, params, estimate), TextDelta, ThinkingDelta, ToolCallProposed, ModelResponseDone (stop reason, usage, cache stats, latency), ModelError, ModelRetry |
| Tool | ToolCallValidated, HookRan, PolicyDecision, ApprovalRequested, ApprovalResolved, ToolStarted, ToolProgress, ToolOutput, ToolFinished, ToolDenied |
| Context | ContextAssembled (layout hash, token breakdown), ContextReduced, CompactionStarted, CompactionDone, MemoryWritten |
| Agents | SubagentSpawned, SubagentMessage, SubagentFinished |
| Files | FileSnapshot, CheckpointCreated, CheckpointRestored |
| Plan and goal | PlanUpdated, PlanApproved, GoalSet, GoalProgress, GoalCompleted |
| Extensions | SkillLoaded, McpServerConnected, McpServerDisconnected, McpToolsChanged, PluginLoaded, ToolForged |
| Security | TaintMarked, EgressRecorded, SandboxViolation, SecretRedacted |
| Usage | UsageRecorded (input, output, cache read, cache write, cost) |

### 3.3 Storage design

- **Segments:** per-session append-only JSONL files `sessions/<id>/seg-000001.raml`, rotated at 64 MB and zstd-compressed on close. JSONL keeps logs greppable and debuggable.
- **Index:** SQLite in WAL mode with tables for sessions, event index (session, seq, kind, ts, turn), tool calls, usage, checkpoints, forks, and an FTS5 table over user and assistant text. The index is always rebuildable from segments.
- **Blob store:** content-addressed by BLAKE3 under `blobs/ab/cdef...`, zstd-compressed. Holds large tool outputs, file snapshots, images and summaries. Deduplicated across sessions, reference-counted, garbage-collected when sessions are archived.
- **Durability:** `log_fsync` policy of `event`, `turn` (default) or `never`. **Write-ahead rule:** `ToolStarted` for any mutating tool MUST be durable before the process is spawned.
- **Crash recovery on open:** scan the last segment and truncate any torn frame; rebuild the index delta; mark in-flight tool calls interrupted (emit `ToolFinished` with status interrupted); reap orphan process groups from the pidfile registry; resume in Idle with a `SystemNotice` so the model learns what happened.

### 3.4 State derivation

`SessionState = fold(events)`. Periodic snapshots (every N events and at turn ends) make resume fast. The model-visible history is a pure function `build_history(events, view) -> Vec<Message>` that applies compaction masks. Events are never deleted: compaction appends events that hide ranges from the model view while the full record remains for replay and audit.

### 3.5 Fork, rewind, resume

- **Fork:** a new session whose first event is `SessionForked{from, at_seq}`. History reads through to the parent up to `at_seq` (copy-on-write, no duplication). Optionally creates a git worktree or branch for file isolation. Editing a past message and regenerating is a fork at that point.
- **Rewind:** appends `SessionRewound{to_seq}` and truncates the model view. Optional file restore from checkpoints. Nothing is destroyed, so a rewind can itself be undone.
- **Resume:** load the latest snapshot plus the tail; start MCP servers lazily; verify cwd and git HEAD; if files changed outside the session since the last checkpoint, record a diff summary notice into context.

### 3.6 File checkpoints

1. **Shadow git repo** at `~/.ram/shadow/<project-hash>.git`, using `GIT_DIR` and a work-tree pointing at the project. Before each batch of mutating tools, commit only changed files (via gix), honoring `.gitignore` plus extra ignores and size caps.
2. **Blob snapshots** for files outside the repo or ignored by it.

A checkpoint is created at every turn boundary that mutated files. Restore checks files out of the shadow commit, including deletions. Side effects outside tracked files (databases, installed packages, remote calls) are NOT restorable, and the engine surfaces a warning listing the uncheckpointed commands that ran.

### 3.7 Privacy, encryption, retention

Secrets are redacted before persistence (section 9.6). Optional at-rest encryption uses XChaCha20-Poly1305 with a key in the OS keychain (`storage.encrypt = true`). Retention via `retention_days` and `ram sessions prune`. Export formats: JSONL, Markdown transcript, HTML and OTLP traces.

---

## 4. Model layer (`ram-model`)

### 4.1 Internal message model

The engine only ever sees one format. Adapters translate to and from provider-native formats.

```rust
pub enum Role { System, User, Assistant, Tool }

pub enum ContentBlock {
    Text { text: String },
    Image { source: ImageSource, detail: Option<Detail> },
    Document { source: DocSource },                    // PDF and similar
    Thinking { text: String, signature: Option<String>, redacted: bool },
    ToolUse { id: CallId, name: String, args: JsonValue },
    ToolResult { id: CallId, content: Vec<ContentBlock>, is_error: bool },
}

pub struct Message { pub role: Role, pub blocks: Vec<ContentBlock>, pub meta: MsgMeta }
// MsgMeta: provenance (user, model, tool, hook, memory, summary), taint labels,
//          cache hint, source event ids, opaque provider payloads for lossless resend
```

**Lossless round trip rule:** provider-opaque fields (thinking signatures, encrypted reasoning items, provider message ids) are stored in `meta.opaque` and sent back verbatim when the provider requires it.

### 4.2 Provider trait

```rust
#[async_trait]
pub trait Provider: Send + Sync {
    fn id(&self) -> &str;
    async fn capabilities(&self, model: &ModelId) -> ModelCaps;
    async fn stream(&self, req: ModelRequest, cancel: CancellationToken)
        -> Result<EventStream, ProviderError>;
    async fn count_tokens(&self, req: &ModelRequest) -> Result<u32, ProviderError>; // optional
    async fn list_models(&self) -> Result<Vec<ModelInfo>, ProviderError>;
}

pub struct ModelRequest {
    model: ModelId, system: Vec<SystemBlock>, messages: Vec<Message>,
    tools: Vec<ToolSpec>, tool_choice: ToolChoice, sampling: Sampling,
    reasoning: ReasoningCfg, max_output_tokens: u32, cache: CachePlan,
    response_format: Option<JsonSchema>, metadata: RequestMeta,
}

pub enum StreamEvent {
    MessageStart, TextDelta(String), ThinkingDelta { text: String },
    ToolCallStart { id: CallId, name: String },
    ToolCallArgsDelta { id: CallId, fragment: String },
    ToolCallEnd { id: CallId },
    Usage(Usage), MessageStop(StopReason), Warning(String),
}
```

`ModelCaps` fields: `context_window`, `max_output`, `effective_context` (from profile), `tool_calling` (native, parallel, text\_fallback), `images`, `pdf`, `reasoning` (none, budget, effort, always), `thinking_roundtrip`, `caching` (none, automatic\_prefix, explicit\_breakpoints), `structured_output`, `streaming_tool_args`, `system_role` (system or developer), `temperature_allowed`.

### 4.3 Adapters

No vendor SDKs. Hand-written `reqwest` plus SSE for speed, binary size and full control.

| Adapter | Covers | Notable handling |
| --- | --- | --- |
| Anthropic Messages | Direct, plus Bedrock and Vertex variants | Explicit cache breakpoints; thinking blocks with signatures round-tripped inside a tool-use turn; interleaved thinking |
| OpenAI Responses | Direct, Azure | Item-based history; encrypted reasoning items for stateless use; automatic prefix caching; we send full history statelessly so our log stays the source of truth |
| OpenAI Chat Completions compatible | DeepSeek, Qwen, Kimi, GLM, Mistral, Groq, OpenRouter, Together, Fireworks, vLLM, SGLang, LM Studio, Ollama | Quirks isolated in profiles: reasoning field names, indexed tool-call fragments, missing stream usage, parallel call support |
| Gemini | Direct, Vertex | Function-call parts, thought signatures, explicit cached content (Proposed) |
| In-process local (Proposed) | llama.cpp via bindings behind a cargo feature | Fully offline mode; grammar-constrained tool calls |

### 4.4 Tool calling for weaker models

Profile field `tool_calling = 'text_fallback'` switches the model to a text protocol:

- Tools are listed in a compact schema form in the prompt. The model emits calls in a fenced block (a `call` element wrapping JSON).
- The parser is streaming and tolerant of partial input. Calls are validated against the tool JSON Schema.
- **Repair loop:** on a parse or validation failure the engine returns a precise error as the tool result (what was wrong, the expected shape) up to N times (`repair_level`).
- **Grammar-constrained decoding** when the backend supports it: GBNF for llama.cpp, guided decoding or structured outputs for vLLM, JSON-schema modes elsewhere. Profile field `grammar = 'gbnf'`, `'json_schema'` or `'none'`.
- **Partial JSON healing:** an incremental JSON parser auto-closes truncated arguments so a model that hits its output limit mid-call still produces a usable, validated attempt or a clear error.

### 4.5 Reasoning handling

`ReasoningCfg { effort: Off/Low/Medium/High/Max, budget_tokens: Option }` is mapped per provider to an effort parameter or a token budget. Reasoning text is streamed as `ThinkingDelta`, stored in full in the log (traceability), and shown by clients collapsed by default. Round-trip rules come from the profile (`must_preserve_in_tool_turn`, `may_drop_after_turn`); redacted or encrypted reasoning is kept opaque. Reasoning tokens count against budgets. **Adaptive effort** (Proposed, eval-gated): raise effort for planning steps and after failures, lower it for trivial follow-up steps.

### 4.6 Prompt caching

The context engine (section 6) produces a `CachePlan`: ordered breakpoints at the end of the static prefix, the end of project memory, the end of stable history, and a rolling breakpoint at the last assistant turn. Adapters map it:

- **Explicit-breakpoint APIs:** place markers at the planned positions, respecting the provider's maximum count.
- **Automatic-prefix APIs:** guarantee a byte-stable prefix, and use a cache-affinity key where the API offers one.
- **Cached-content APIs** (Proposed): create and reference cached content for large static context.

**Cache telemetry:** record cache read and write tokens per request and the hit ratio. A **cache-bust detector** compares the prefix hash between consecutive requests and raises a warning in `/context` and the logs when the prefix changed unexpectedly. This is a regression test target: no engine feature may bust the cache outside a documented event (model switch, compaction, config reload at turn boundary).

### 4.7 Reliability

| Concern | Behavior |
| --- | --- |
| Retries | Exponential backoff with full jitter (base 500 ms, cap 30 s, max 6) for 429, 5xx, network errors and dropped streams; honor `retry-after`. No retry on other 4xx, except `context_length` (triggers emergency compaction) and transient 400s listed in the profile |
| Mid-stream failure | Partial text is kept on screen marked partial; the request is resent. If the partial output already contains complete tool calls and the profile allows it, those are kept |
| Failover | `fallbacks = [...]` chain on persistent error or overload. Switching re-renders the prompt for the new profile (cache loss is logged). Sticky for N turns, then the primary is probed again |
| Rate-limit governor | Token buckets per provider, key and model fed by rate-limit headers, shared across all sessions and subagents in the daemon. Fair queue with priority: interactive main agent over subagents over background jobs |
| Circuit breaker | Per endpoint: open after repeated failures, half-open probes |
| Timeouts | Connect 10 s; first byte 60 s (longer for reasoning models via profile); idle stream 120 s; total per call configurable |
| Streaming parse | Incremental SSE and JSON parsing with zero-copy slices where possible |

### 4.8 Authentication

- API keys from env or the OS keychain (`keyring` crate). `ram auth login/list/logout`.
- AWS SigV4, GCP application default credentials, Azure AD, custom headers, mTLS, HTTP(S) and SOCKS proxies, custom base URLs, gateways.
- Multiple keys per provider with round-robin on rate limit.
- OAuth device or PKCE flows for providers that offer them. **(Open)** Legal review: some providers restrict using consumer subscription logins from third-party harnesses. Default to API keys.
- Keys never enter context or logs (redaction, section 9.6).

### 4.9 Model profiles (the core differentiator)

A profile describes how to get the best behavior from a specific model. Layers: built-in defaults, then a signed community registry (updatable), then user overrides. Matching is by glob on `provider/model`.

```toml
[model]
match  = ['provider-b/model-fast*']
family = 'openai-chat-compat'

[caps]
context_window    = 128000
effective_context = 64000        # quality degrades beyond this
max_output        = 16000
tool_calling      = 'native'     # native, text_fallback
parallel_tools    = true
images            = false
reasoning         = 'always'     # none, budget, effort, always
reasoning_field   = 'reasoning_content'
caching           = 'automatic_prefix'

[quirks]
usage_in_stream = 'final_chunk'
tool_args_fragmenting = 'indexed'
drops_tool_ids = false
requires_empty_content_with_tool_calls = true

[behavior]
edit_format = 'apply_patch'      # str_replace, apply_patch, whole_file
prompt_variant = 'concise-v3'
max_tool_output_tokens = 6000
compact_at = 0.55
repair_level = 2

[sampling]
temperature = 0.2
top_p = 0.95
```

**Tuning loop** (see 11.9): `ram eval tune` sweeps prompt variant, edit format, compaction threshold and tool presentation against the eval suite, then writes the winning profile. Profiles are distributed through the signed registry so every user benefits from the best settings for each model.

### 4.10 Router

Roles: `main`, `planner`, `explorer`, `executor`, `reviewer`, `summarizer`, `title`, `classifier`.

- **Static map:** role to model, set in config or per subagent definition.
- **Cascade** (Proposed, eval-gated): try a cheap model for steps flagged easy and escalate on failure signals (repeated tool errors, failing tests).
- **Budgets:** per session, per day, per subagent. Hitting one stops gracefully (section 5.4).
- **Mid-session switch:** allowed. The engine re-renders the prompt for the new profile (cache miss), drops incompatible reasoning blocks, and logs `SessionConfigChanged`.
- All routing decisions are logged as events so they can be evaluated.

### 4.11 Usage and cost accounting

`Usage { input, output, cache_read, cache_write, reasoning }` per request, priced from a versioned, updatable price table, aggregated per session, agent, turn and tool step. Budgets are enforced before a request (using the estimate) and after it (using real usage). Costs appear in events and the status line.

### 4.12 Conformance suite

Every adapter MUST pass cassette-based fixtures (recorded, with secrets scrubbed) for: plain text, streaming tool call, parallel calls, tool error round trip, thinking round trip, image input, context-length error, 429 retry, mid-stream disconnect and usage accounting. A nightly job runs the same suite against live endpoints with real keys. A new provider is complete when it implements the trait and passes the suite.

---

## 5. Agent loop and turn engine (`ram-core`)

### 5.1 Turn state machine

```
Idle -> Preparing -> Sampling -> (no tool calls) -> Finishing -> Idle
                        |
                        v
                   Dispatching -> AwaitingApproval -> Executing -> Sampling
                        ^_________________________________________|

Compacting can interleave before Sampling. Any state --interrupt--> Interrupted -> Idle.
```

`Preparing` runs `UserPromptSubmit` hooks and assembles context. `Finishing` runs stop hooks and the verification gate.

### 5.2 One step, precisely

```rust
loop {
    check_budgets()?;                                // steps, tokens, cost, wall time
    drain_steering_queue();                          // user messages sent mid-turn
    if ctx.needs_compaction() { ctx.compact().await?; }
    let req  = ctx.assemble(&profile, &tools);       // cache-stable layout
    let resp = stream_model(req, &cancel).await?;    // emits deltas as events
    log(&resp);
    let calls = resp.tool_calls();
    if calls.is_empty() {
        match finishing_gate(&resp).await? {         // stop hooks and verification
            Gate::Done => break,
            Gate::Continue(note) => { ctx.push_system_note(note); continue; }
        }
    }
    let results = dispatch(calls).await;             // full pipeline per call (7.4)
    log(&results);
    ctx.push(results);
    detect_loops_and_stalls();
}
```

### 5.3 Steering, queueing, interrupts

User input that arrives mid-turn carries a `queue_policy`:

- `steer`: injected at the next step boundary as a user message tagged steering, so the model can change course without losing work.
- `after`: queued as the next turn.

**Interrupt** cancels the in-flight stream and tools. Partial assistant output is retained and marked interrupted. For every pending tool call the engine synthesizes a tool result saying it was interrupted, because providers reject a transcript where a tool use has no result.

### 5.4 Budgets and stop conditions

Per-turn and per-session limits: `max_steps` (default 200 interactive), `max_wall_time`, `max_cost`, `max_tokens`. Hitting a limit is a graceful stop: the engine produces a short status summary and leaves the session resumable. It is not an error.

### 5.5 Loop and stall detection

**Signals:** the same normalized tool call 3 or more times; the same error repeated; A/B alternation patterns; many steps with no file change and no novel successful tool result; token spend with no progress.

**Response ladder** (each rung logged):

1. Inject a corrective note naming what repeated and suggesting a different approach.
2. Raise reasoning effort or switch to the planner model for one step.
3. Force a reflection step: summarize what was tried and learned.
4. Interactive: pause and ask the user. Headless: stop with a diagnostic.

### 5.6 Verification gate

Before accepting done for a turn that modified files, run the configured verify commands (auto-detected test, lint, typecheck and build; overridable in `.ram/config.toml` under `[verify]`) in the sandbox, with reduced output. Modes: `enforce` (failures feed back into the loop, at most 3 retries) or `advise` (report only). The gate runs only if files changed since the last verification. A read-only **reviewer subagent** may compare the diff against the request to catch missing work (Proposed, eval-gated).

### 5.7 Plan mode

Mutating tools are hidden and denied. The model has `update_plan` and `exit_plan_mode`.

1. Read-only exploration, optionally with explorer subagents.
2. The model writes a plan (stored as a blob and optionally in `.ram/plans/`).
3. `exit_plan_mode` raises an approval request containing the plan.
4. The user approves (choosing the permission mode to execute in), edits the plan, or rejects with feedback.
5. Plan items become the tracked todo list, re-injected in the volatile tail each step.

Per-step approval with a checkpoint at each step is a Proposed option.

### 5.8 Todo and plan tracking

`update_plan` takes items `{id, text, status}` with status pending, in\_progress, completed or blocked. The engine enforces a single in\_progress item, persists the list in session state and the memory scratch directory, and re-injects it after compaction.

### 5.9 Modes, effort, speed

Three orthogonal controls, each switchable mid-session by any client or slash command: **mode** (plan, ask, auto-edit, auto, locked), **effort** (reasoning level) and **speed** (fast profile: smaller model and lower effort).

### 5.10 Determinism and replay

`ram replay <session>` re-runs a session from the recorded model outputs with no network. Tools either re-execute in a scratch copy of the workspace or are mocked from recorded outputs (`--mock-tools`). Sampling parameters and seeds are recorded. Uses: regression-test engine changes against real traces, test compaction changes, and fork what-if runs with a different model.

### 5.11 System prompt assembly

The static prompt is composed from versioned modules embedded in the binary and templated (minijinja): core behavior, tool-use policy, safety and injection guidance, profile overlay, output style. Variants are chosen by profile (`prompt_variant`). Enterprises can append or replace modules by config. Every module has an eval history. **No timestamps or volatile data in the static part**; environment details (OS, shell, cwd, git state, date) go in the volatile tail (section 6.2).

### 5.12 Output styles

Selectable style modules (concise, explanatory, learning, reviewer, custom) that alter only the style block of the prompt. Files in `output-styles/`.

### 5.13 Engine-level slash commands

Implemented in the engine so every client gets them: `/help /model /effort /mode /plan /compact /context /clear /rewind /fork /resume /agents /skills /mcp /plugins /hooks /memory /init /review /diff /cost /export /status /doctor /sandbox /permissions /goal /verify /forge /theme /bug`. A command is either a prompt expansion or a direct action (`Command` trait). Custom commands are markdown files (section 10.5).

---

## 6. Context engine (`ram-context`)

The goal: spend tokens only on what changes the next decision, keep the cache hot, and lose nothing that matters when history is compressed.

### 6.1 Responsibilities

Token accounting, prompt layout and cache planning, tool-output reduction, history compaction, memory, retrieval, subagent result capping, and inspection.

### 6.2 Cache-stable prompt layout

```
[1] System prompt (static modules + profile overlay)           STATIC       breakpoint A
[2] Built-in tool specs, deterministic order                   STATIC
[3] Project memory: AGENTS.md chain + always-on rules           SEMI-STATIC  breakpoint B
[4] Skills index: name + one-line description                  SEMI-STATIC
[5] Deferred tool index: names only                            SEMI-STATIC
[6] Conversation history (append-only, masked by compaction)   STABLE       breakpoint C (rolling)
[7] Volatile tail: date, cwd, git status, plan state, notices   VOLATILE     never cached
```

**Rules**

- **C1** Serialization is deterministic: sorted keys, ordered collections, no hash-map iteration order.
- **C2** Segments 1 to 5 change only at documented events: compaction, model or profile switch, config reload at a turn boundary, new session.
- **C3** New tools (MCP, forged) never edit segment 2. They arrive through the deferred index and are called through the proxy (section 7.2).
- **C4** Volatile data lives only in segment 7, injected as the final message, never in the system prompt.
- **C5** Facts that change mid-session (a file edited outside the engine, a background job finished) are appended as new messages, never patched into older ones.

### 6.3 Token accounting

- **Authoritative:** provider-reported usage after each response. **Between responses:** a per-family tokenizer (BPE via `tiktoken-rs` or HF `tokenizers`), falling back to a bytes-per-token heuristic whose factor is calibrated online per model as an exponential moving average of actual over estimated.
- **Ledger by category:** system, tools, memory, skills, user turns, assistant turns, tool results (per tool), thinking, volatile, images. Exposed through `context/inspect`.
- **Budget:** `window = min(context_window, effective_context)`; `reserve_output` defaults to min(max\_output, 16k). **Soft** threshold `compact_at` (default 0.70 of window minus reserve, profile-overridable) triggers compaction at the next step boundary, never mid tool batch. **Hard** threshold (0.90) triggers emergency compaction at once. A provider `context_length` error triggers emergency compaction and one retry.

### 6.4 Tool-output reduction (runs before a result enters context)

1. **Redact secrets** (section 9.6).
2. **Normalize:** strip ANSI, collapse carriage-return progress lines, collapse repeated lines with counts, trim whitespace.
3. **Tool-specific reducer:**
   - Test runners (pytest, jest, cargo test, go test, JUnit XML): counts plus failing tests with trimmed traces.
   - Compilers and linters: errors first, grouped by file, capped.
   - `git diff`: stat first, then hunks up to budget.
   - Directory listings and grep: grouped by directory or file with caps.
   - Logs: head, tail and error lines.
   - JSON: shape plus samples. HTML: readability to markdown.
4. **Budget:** above `max_tool_output_tokens` (default 8000, profile-overridable) keep 40% head and 40% tail with a marker, save the full output as a blob, and tell the model it can call `artifact_read(id, range or grep)`.
5. **Log** a `ContextReduced` event with tokens saved.

Reducers are pluggable: built-ins in Rust, custom ones via plugins or forge (Proposed).

### 6.5 Compaction ladder

Triggered at the soft threshold. Tiers run in order until usage is under `compact_to` (default 0.45).

| Tier | Action |
| --- | --- |
| T0 Dedupe | A file read followed by a later read or edit of the same file: stub the older result. Same for repeated identical commands, greps and listings |
| T1 Stale eviction | Tool results older than `stale_after_steps` (default 12) become stubs naming the tool, the artifact id and the token size, with a one-line gist. **Pinned and never evicted:** results referenced by the active plan, the most recent error under investigation, user-attached files |
| T2 Thinking eviction | Drop reasoning blocks from before the current tool-use turn where the provider allows |
| T3 Summarize | Pick the unpinned range, leaving the last `keep_recent_turns` (default 6) verbatim and never splitting a tool use from its result. The summarizer role produces a structured summary (6.6). The summary replaces the range through a compaction mask event |
| T4 Hand-off | Last resort or `/clear --keep`: a new context seeded with system, memory, the latest summary, plan, scratchpad and the last two turns |

**Verbatim guarantee:** every user message and every explicit user constraint survives compaction word for word (in `user_requests` or as retained messages).

### 6.6 Summary schema

```yaml
goal: string                      # overall objective, in the user's words where possible
user_requests: [string]           # verbatim, in order
constraints_and_preferences: [string]
decisions: [{what, why}]
files: [{path, status: read|edited|created|deleted, notes}]
commands_run: [{cmd, outcome}]    # notable ones only
findings: [string]                # facts learned about the codebase or environment
errors_open: [{error, attempts_so_far}]
plan: [{item, status}]
next_steps: [string]
open_questions: [string]
```

The summarizer prompt is versioned and evaluated. Output is validated against the schema (structured output when the model supports it) and retried on invalid output. **Deterministic fallback:** if the summarizer fails twice, build a mechanical summary from events (user messages, plan, file list, last errors) with no LLM, then proceed to T4 if still over budget. The summary is inserted as the first history message with provenance `summary`.

### 6.7 Rehydration after compaction

Re-inject, bounded: plan state, scratchpad notes, currently active skills (bodies), and fresh excerpts of the top K recently edited files (`rehydrate_files`, default 3), so the model sees current content rather than stale memory. Nothing else is re-read.

### 6.8 Memory system

1. **Instruction memory.** `AGENTS.md` chain merged top-down: managed, then `~/.ram/AGENTS.md`, then repo root. Nested directories load lazily the first time the model touches files in that subtree, as an appended message. `CLAUDE.md` is an alias. `@path` imports with depth limit 5 and cycle detection. Size cap per file (default 20k tokens, warns). `.ram/rules/*.md` with frontmatter `paths: [globs]` activate when matching files are touched.
2. **Session scratchpad.** `NOTES.md` in the session memory directory, written and read through the `memory` tool, re-injected after every compaction (cap 2k tokens, oldest trimmed).
3. **Persistent memory.** `~/.ram/memory/<project-hash>/` with an index file (`MEMORY.md`, always loaded, capped at 200 lines or 2k tokens) and topic files loaded on demand. Entries carry provenance (session, event), timestamp and confidence. **Auto-memory** (Proposed, opt-in): a background curator proposes memory edits as diffs at session end or at compaction; the user reviews them with `/memory`.
4. **Team memory** (Proposed): git-tracked `.ram/memory/` or a server-backed store.

**Poisoning defenses:** memory is written by the model and read back later, so it is tainted. It sits below the system prompt in the instruction hierarchy (section 9.5), can never alter policy, and writes to `AGENTS.md` or memory files go through the permission engine like any file write.

### 6.9 Retrieval and code index (`ram-index`)

- **Repo map.** Tree-sitter parses the project (language packs for the top \~40 languages) into definitions and references, giving a symbol graph. Files and symbols are ranked with personalized PageRank seeded by files already in context and files mentioned in the conversation. A token-budgeted map (default 1.5k tokens) of the most relevant signatures is rendered. Updates are incremental via `notify` and a content-hash cache.
- **Lexical.** ripgrep crates for on-demand search. A `tantivy` BM25 index with code-aware tokenization (camelCase, snake\_case) is built lazily in the background for larger repos.
- **Semantic** (Proposed): local ONNX embedding model or a provider embeddings API, stored in a local vector index, fused with BM25 by reciprocal rank fusion. Off by default; ships only if evals show lift.
- **LSP manager.** Spawns language servers on demand (rust-analyzer, TypeScript, Pyright, gopls, clangd and others) with auto-detection and install guidance. Diagnostics after an edit are pushed into the edit result (errors in touched files only). Definition, references, hover, rename and workspace symbols are exposed as the `lsp` tool.
- **`codebase_search`** unifies lexical, symbol and optional semantic search with token-budgeted output. Git recency and churn boost ranking; `.gitignore` is honored through the `ignore` crate.

### 6.10 Context firewalls

Subagent results are capped (default 2k tokens) and structured: summary, key files, findings, artifact ids. The full transcript stays in the child log; the parent can fetch ranges with `agent_transcript` when truly needed.

### 6.11 Progressive disclosure

- Skills: index only until chosen. MCP and forged tools: names only until searched.
- Large files: `read` returns a tree-sitter outline plus the head when no range is given above the cap.
- Images: downscaled to each provider's useful maximum and counted accurately. PDFs: page ranges, extracted text, page images on request. Notebooks: cell-wise. Binary files: detected and refused with guidance.

### 6.12 Context inspector

`/context` and `context/inspect` return: window, used, reserve; a category table with tokens and percentages; the ten largest items; cache stats (hit ratio over the last 5 requests, prefix-hash status); a forecast of steps until the soft threshold at the current burn rate; and actionable suggestions such as 3 stale test logs total 12k tokens, run /compact.

### 6.13 Configuration

```toml
[context]
reserve_output_tokens  = 16000
compact_at             = 0.70     # fraction of usable window
compact_to             = 0.45
hard_limit             = 0.90
keep_recent_turns      = 6
stale_after_steps      = 12
max_tool_output_tokens = 8000
repo_map_tokens        = 1500
rehydrate_files        = 3
summarizer_role        = 'summarizer'
```

All defaults are starting points. The tuning loop (11.9) sets per-model values from eval results.

### 6.14 Evaluating the context engine

**Context-Torture suite:** long synthetic and real-trace tasks (multi-hour refactors, large repositories) that test needle recall (a fact from early in the session), instruction retention (a constraint given at turn 2 must still hold at turn 80), and edit consistency across compactions. **Metrics:** task success against an uncompacted large-window baseline, recall accuracy, tokens per step, cost per task, cache hit ratio. **CI gate:** no regression of more than 1 point; every reducer or threshold change requires a run on replayed traces.

---

## 7. Tool system (`ram-tools`)

### 7.1 Tool trait

```rust
#[async_trait]
pub trait Tool: Send + Sync {
    fn spec(&self) -> &ToolSpec;                                      // name, description, schema, annotations
    fn classify(&self, args: &Value, env: &Env) -> Classification;    // risk class + resources touched
    fn preview(&self, args: &Value, env: &Env) -> Option<Preview>;   // diff or command shown at approval
    async fn run(&self, ctx: ToolCtx, args: Value) -> ToolResult;    // streams progress through ctx
}

pub struct ToolSpec {
    name: String, description: String, input_schema: JsonSchema,
    output_schema: Option<JsonSchema>, annotations: Annotations,
    source: Source, defer: DeferMode,
}
// Annotations: read_only, destructive, idempotent, open_world, parallel_safe
// Source: Builtin, Mcp{server}, Forge{id}, Plugin{id}, Skill{id}
// ToolClass: ReadOnly, Write, Exec, Network, Destructive, Meta
// Resource: Path{path, mode}, Net{host}, Process, Secret{name}, Browser{tab}
```

`ToolResult` carries content blocks (text or image), `is_error`, an optional structured payload, an `output_id` blob reference for spilled output, and metrics.

### 7.2 Registry, naming, deferral

- **Names:** `snake_case`. Built-ins are plain (`read`). MCP tools map to `server__tool`, forged to `forge__name`, plugin to `plugin__tool`. Built-ins win collisions; others error. A stable name mapper enforces provider limits (letters, digits, underscore, hyphen, max 64).
- **Presentation:** tool descriptions are versioned prompt text with eval history. The profile selects a variant (`verbose`, `concise`, `with_examples`). Order is deterministic.
- **Deferral (default for MCP and forged tools):** when total tool-spec tokens exceed 5% of the window or the count exceeds 20, tools are listed by name in the deferred index (segment 5) and left out of the tools array. The model calls `tool_search(query)`, which returns full specs as a normal message. Two invocation modes:
  - `proxy` (default): the model calls `use_tool{name, args}`; the engine validates against the real schema server-side. The tools array never changes, so the cache stays hot.
  - `activate`: the tool joins the tools array from the next step. This invalidates the cache once; profiles may choose it for models that call directly more reliably.

### 7.3 Scheduler

Each call reports its `resources`. Two calls **conflict** when they write the same path or a path prefix (after canonicalization), read what another writes, share one shell session, or share an exclusive resource such as a browser tab. Non-conflicting calls run concurrently (`max_parallel_tools`, default 8); conflicting calls run in emitted order. Results return to the model in call order regardless of completion order. **Eager dispatch:** read-only calls start as soon as their arguments finish streaming; mutating calls wait for the complete response and any approval.

### 7.4 Dispatch pipeline

```
 1 parse       incremental JSON -> Value, partial JSON healed; unknown tool -> error listing near matches
 2 validate    JSON Schema; optional safe coercions per profile; error explains the fix
 3 normalize   realpath, symlink resolution, ~ expansion, cwd resolution
 4 classify    class + resources
 5 hooks       PreToolUse (may allow, deny, ask, rewrite args, add context)
 6 policy      rules + mode + taint -> allow, ask or deny
 7 approval    if ask: protocol request; edited args are re-validated
 8 checkpoint  snapshot targets for Write or Exec (section 3.6)
 9 execute     in sandbox; streamed progress; timeout; cancellation
10 reduce      redact + reducer + budget (section 6.4)
11 hooks       PostToolUse (may add context or block continuation)
12 log+return  ToolFinished event; result pushed into context
```

Every stage emits events. A failure at any stage becomes a model-visible error result with a concrete remedy. Tool failure never crashes the loop.

### 7.5 Built-in catalog (v1)

**File tools**

| Tool | Class | Behavior and key parameters |
| --- | --- | --- |
| `read` | ReadOnly | `path`, `offset`, `limit`, `pages`, `mode` (text, outline, raw). Numbered lines, default 2000 lines, long lines truncated. Large file without a range returns outline plus head. Images become image blocks. PDFs give text with page markers. Notebooks are cell-wise. Records path, mtime and hash in the session `read_set` |
| `edit` | Write | `path`, `old_string`, `new_string`, `replace_all`. Algorithm in 7.6 |
| `multi_edit` | Write | `path`, `edits[]` applied in order, all or nothing |
| `apply_patch` | Write | Multi-file patch with add, update, delete and move. Accepts the begin/end-patch block format and unified diff. Atomic across files |
| `write` | Write | `path`, `content`. Refuses to overwrite an existing file that was not read first. Creates parent directories, preserves mode, line endings and BOM |
| `glob` | ReadOnly | `pattern`, `path`. Sorted by modification time, capped at 500, ignore-aware |
| `grep` | ReadOnly | In-process ripgrep engine: `pattern`, `path`, `glob`, `type`, `output_mode` (files, content, count), context lines, `-i`, `multiline`, `head_limit`, `offset` |
| `list_dir` | ReadOnly | Depth-limited tree, ignore-aware |
| `fs_ops` | Destructive | `move`, `copy`, `mkdir`, `delete`. **Delete moves to `~/.ram/trash`** so it is recoverable; always checkpointed |

**Execution**

| Tool | Class | Behavior |
| --- | --- | --- |
| `bash` | Exec | `command`, `timeout_ms` (default 120000, max 600000), `cwd`, `description`, `background`, `session` (named persistent shell, default main). See 7.7 |
| `job_list`, `job_output`, `job_wait`, `job_kill` | Exec | Background job control. `job_output` reads incrementally from a cursor with optional regex filter. `job_wait` blocks until a pattern, exit or timeout |
| `repl` (Proposed) | Exec | Persistent Python or Node REPL |
| `terminal` (Proposed) | Exec | Virtual terminal emulator (vt100) giving the model a screen snapshot and key input, for interactive programs such as debuggers and TUIs |

**Code intelligence** `lsp` (definition, references, hover, rename, symbols, diagnostics), `repo_map`, `codebase_search`, `ast_grep` (structural search and rewrite with metavariables and a rewrite preview), `format`, `lint`, `test` (auto-detected runner, filter by file or name, reduced output), `build`.

**Git and platform** `git` is a typed wrapper (status, diff, log, show, blame, branch, switch, add, commit, stash, worktree, merge, rebase with conflict assistance) over gix with CLI fallback. Dangerous forms (force push, reset --hard, clean -fd, branch -D) are classified Destructive. Pull-request and issue operations go through `gh` or a connected GitHub MCP server.

**Web and browser**

| Tool | Behavior |
| --- | --- |
| `web_fetch` | `url`, `prompt`, `max_tokens`. Readability extraction to markdown; handles PDFs and redirects; 15-minute cache; falls back to the browser for JS-rendered pages with `render=true`. Output is untrusted (taint) |
| `web_search` | Pluggable backends: the model API's native search when available, Brave, Tavily, Exa, SearxNG, Google CSE or an MCP server. Domain allow and deny lists. Results are untrusted |
| `browser` | Actions: open, navigate, snapshot (accessibility tree with stable element refs, token-efficient), click, type, press, select, scroll, screenshot, wait\_for, tabs, console and network logs, downloads, uploads, gated `eval`. Isolated ephemeral profile over CDP. Attaching to the user's own browser is Proposed and heavily gated |
| `computer` (Proposed, desktop only) | Screenshot, click, type, key, scroll, drag with coordinate scaling. Requires client capability, explicit enablement and a dedicated VM or container |

**Orchestration and interaction** `spawn_agent`, `agent_send`, `agent_wait`, `agent_list`, `agent_stop`, `agent_transcript`; `mailbox_send`, `mailbox_read` (teams); `update_plan`, `exit_plan_mode`; `ask_user` (questions with options, multi-select or free text; errors in headless mode); `goal_update`, `goal_complete` (requires evidence).

**Knowledge and meta** `memory`, `skill`, `tool_search`, `use_tool`, `artifact_read` (id, range, grep, head, tail), `schedule` (cron or one-off agent runs), `wait` (time, job exit, file change or webhook), `notify` (gated), `forge`, `code_mode`, `ram_help` (answers questions about the engine from embedded docs).

### 7.6 Edit algorithm (`ram-edit`)

1. **Guard.** The file must be in the session `read_set` with unchanged mtime and hash. Otherwise return an error telling the model to read it again.
2. **EOL handling.** Detect the file's line endings; convert model strings (assumed LF) to match on write; preserve final newline state and BOM.
3. **Match ladder.**
   - (a) Exact substring. Exactly one match: apply. More than one without `replace_all`: error listing each match with line numbers and asking for more context.
   - (b) Whitespace-normalized match (trailing space, line endings, tabs versus spaces).
   - (c) Indentation-normalized match: strip the common indent difference and re-indent `new_string` to the target. Only when the match is unique.
   - (d) Fuzzy line-window match with similarity at least 0.92 and a margin of at least 0.05 over the runner-up (profile flag `edit_fuzzy`). The result tells the model exactly which lines were replaced.
   - (e) Failure: return the closest candidate snippet with line numbers and a small diff against `old_string`. This single detail recovers most failed edits.
4. **Quote normalization:** smart quotes and straight quotes treated as equal.
5. **Atomic apply:** write a temp file in the same directory, fsync, rename. Preserve mode and owner where possible. Edit a symlink's target, not the link.
6. **Result:** a unified diff snippet with new line numbers (so the model need not re-read), plus an LSP diagnostics delta for the file (errors only, at most 20, 500 ms budget).
7. **Approval preview:** the unified diff, rendered by the client.

**Fuzz and property tests:** applying old to new then reversing restores the original; the matcher never silently picks among multiple matches; the patch parser never panics on arbitrary input. `apply_patch` locates each hunk by context lines using the same ladder with line-number hints, stages all files in memory, and applies nothing if any hunk fails, reporting the failing hunk and its closest match.

### 7.7 Bash internals

- **Persistent shell** over a PTY inside the sandbox (user's shell or detected default). A wrapper prints a sentinel with exit code and cwd after each command. Environment and cwd persist across calls.
- **Environment scrubbing:** inherit only an allowlist (PATH, HOME, LANG, TERM and similar); drop variables whose names match KEY, TOKEN, SECRET, PASSWORD, AWS\_ and similar unless listed in `sandbox.env_allow`. Non-interactive defaults: `CI=1`, no pager, `TERM=dumb` for the model view while the UI keeps full ANSI.
- **Timeout behavior:** `on_timeout = 'promote'` (default) turns a long-running command into a background job and returns partial output with a job id so the model can poll; `'kill'` terminates the process group.
- **Output:** line-buffered streaming, coalesced; a 1 MB head-and-tail ring buffer in memory, spilling to a blob.
- **Interactive prompts** (password, y/n, pagers): detected by heuristics; the engine fails fast with a hint or routes to `ask_user`.
- **Classification (`ram-shell`)** uses a tree-sitter-bash AST:
  - Split compound commands (`&&`, `||`, `;`, pipes, subshells, command substitution, process substitution, heredocs); classify each simple command; allow rules must allow every part.
  - Unwrap wrappers (`sudo`, `env`, `xargs`, `nice`, `find -exec`) to the inner command. `eval`, `source`, `bash -c` and `python -c` recurse when the argument is a literal and are otherwise treated as unknown and asked.
  - Record redirection targets as write resources.
  - A parse failure or unknown syntax is classified Exec-unknown and asks.
  - A read-only allowlist (`ls`, `cat`, `rg`, `git status`, `git diff`, `git log` and similar) excludes unsafe flag forms (`git -c`, `find -delete`, `sed -i`, `awk` with `system`).

### 7.8 Result format

Results begin with a minimal consistent header (exit code, duration, truncated flag, artifact id) followed by output. The profile chooses `plain` or `tagged` rendering, since models respond differently to each.

---

## 8. Forge and code mode (`ram-ext`)

### 8.1 Why

Forge lets the model or the user create new tools at runtime. Tools persist, version, test themselves and travel in plugins, so the engine improves with use. Code mode lets the model orchestrate many tool calls in one step without round trips or context bloat.

### 8.2 Manifest (`tool.toml`)

```toml
[tool]
name        = 'pg_slow_queries'              # ^[a-z][a-z0-9_]{1,40}$
description = 'List the N slowest queries from pg_stat_statements. Use when diagnosing database latency.'
version     = '0.1.0'
scope       = 'project'                      # session, project, user
defer       = 'auto'                         # auto, never, always

[params]
limit = { type = 'integer', default = 10, maximum = 100 }

[backend]
kind    = 'script'                           # template, http, script, wasm, mcp, workflow, prompt
runtime = 'python'
entry   = 'run.py'                           # JSON on stdin, JSON on stdout

[permissions]
network   = ['localhost:5432']
fs_read   = ['./']
secrets   = ['PGPASSWORD']                   # named references, never inline values
timeout_s = 30
max_mem_mb = 256

[[tests]]
input  = { limit = 3 }
expect = { exit = 0 }

[meta]
provenance = 'model'                         # human, model, plugin
```

### 8.3 Backends (safest first)

| Kind | Description |
| --- | --- |
| `template` | A command template with typed parameters inserted as individual argv elements. No shell interpolation, so no injection. `shell = true` is allowed but classified Exec-unknown and always asked |
| `http` | Method, URL template (host must be in `permissions.network`), headers with secret references such as `${secret:NAME}`, JSON body template, JSONPath response extraction, retry policy |
| `script` | Python, Node, Bash or embedded Lua. JSON in, JSON out; stderr captured as logs; non-zero exit is an error. Dependencies install into a tool-local environment, with network allowed only during install and only with user approval |
| `wasm` | A WASI component implementing the `ram:tool/run` WIT world, run in wasmtime with fuel and memory limits and capabilities taken from the permissions block. Intended for distributed and untrusted tools |
| `mcp` | Wrap, filter, rename or pre-fill arguments of tools from an MCP server, for example exposing only a read-only subset |
| `workflow` | A deterministic DAG of tool calls with templated arguments, conditions and result mapping. Runs in the engine with no model round trips; every step still passes the dispatch pipeline and policy |
| `prompt` | A tool backed by a constrained subagent with a fixed prompt and model (for example `summarize_logs`) |

### 8.4 The `forge` tool

One model-facing tool with an `action` field:

- `create {manifest, files}`: lint, run tests in the sandbox, request permission approval, register.
- `test {name, cases?}`, `update {name, patch or manifest, files}` (new version; changed permissions or code re-trigger approval), `list`, `show`, `delete`, `rollback`, `publish {name, target}`.
- `import_openapi {spec, include?, auth?}`: generate one `http` tool per operation with cleaned names and descriptions, filtered to what the user wants.
- `wrap_cli {command}`: run `--help` and subcommand discovery in the sandbox, draft `template` tools for subcommands, test with safe examples, hand to the user for review.
- `from_trace {session, range}` (Proposed): synthesize a tool or workflow from a successful sequence of steps, so a one-time procedure becomes reusable.

**Lifecycle:** draft, lint, sandboxed test, permission review, register at a turn boundary, versioned store, usage telemetry, and automatic improvement suggestions when a tool's failure rate rises.

### 8.5 Lint rules

Valid schema with `additionalProperties: false` by default; description says when to use the tool; no name collisions; minimal permissions (warn on wildcard hosts or broad write paths); at least one test for non-template tools; secrets not inlined (pattern scan); shellcheck or ruff results when those tools are present; size caps; deterministic test output.

### 8.6 Security model (critical)

- **Provenance** `model` flows into policy. Creating or updating a tool requires explicit user approval showing the manifest, the code and the permission diff. Approvals are remembered per content hash.
- **Ceiling:** a forged tool's effective permissions are the intersection of its declared permissions, the session policy and the managed policy. It can never request a secret the session cannot already use.
- **Network off by default.** Hosts are explicit. Resolved IPs are checked, with private ranges blocked unless declared, and the egress proxy defends against DNS rebinding.
- **Isolation:** runs only in the sandbox with its own writable temp directory; engine state directories and the engine protocol are unreachable.
- **Hash pinning:** any change to code or manifest invalidates earlier approvals.
- **Taint:** output is untrusted by default if the tool touches the network or reads outside the workspace.
- **No self-escalation:** tools cannot register hooks, modify policy or call `forge`. The `forge` tool itself is classified Meta and is gated below `auto` mode.
- **Publishing:** signed with the author's key; the manifest lists permissions; marketplace scanning applies.
- **Limits and audit:** CPU, memory, time and output caps. Every creation emits `ToolForged` with the manifest hash, diff and approver.

### 8.7 Storage and registration

Session-scope tools live in session blobs. Project-scope tools live in `.ram/tools/<name>/`, user-scope in `~/.ram/tools/<name>/`, with versions under `versions/<hash>/` and a `current` pointer (`ram tools rollback <name>`). New tools register as `defer = auto`, so they appear in the deferred index and are called through `use_tool` with no prompt-prefix change. `ram forge promote <name>` pins a tool into the static list for future sessions.

### 8.8 Code mode (programmatic tool calling)

`code_mode` takes a script and runs it in an embedded, sandboxed JavaScript runtime (QuickJS through `rquickjs`) with no filesystem or network of its own. Every available tool is exposed as an async function: `tools.read({...})`, `tools.grep({...})`, `tools.mcp.server.tool({...})`. The script can loop, branch, run `Promise.all` and keep variables. **Only the returned value and capped `log()` lines enter the model's context.**

- **Policy still applies per call:** each tool call from the script passes the full dispatch pipeline (policy, approval, hooks, sandbox, logging). If approval is needed, the script is suspended until the user answers.
- **Limits:** 120 s CPU time, 64 MB memory, at most 200 tool calls, output cap. No dynamic code loading.
- **Typed bindings:** the engine generates compact TypeScript-style declarations from tool JSON Schemas. They are included in the tool description or fetched on demand through `tool_search`.
- **Taint:** if a script has received data from an untrusted tool, any later exfiltration-class call in the same script requires approval (a conservative whole-script flag, since fine-grained tracking inside arbitrary code is unreliable).
- **Python variant** (Proposed): a sandboxed subprocess with a generated stub library that calls back to the engine over a local socket.
- **Evaluation:** compare tokens, latency and success against step-by-step calling on multi-step data tasks (scan hundreds of files, aggregate MCP results, parse and filter outputs).

---

## 9. Security (`ram-policy`, `ram-sandbox`)

An agent that runs commands is a security risk by design. Security is a core feature of the engine, built as layered controls where no single layer is assumed sufficient.

### 9.1 Threat model

| Threat | Primary controls |
| --- | --- |
| Prompt injection from web pages, files, issues, MCP output, dependency docs | Instruction hierarchy, spotlighting, taint tracking, the lethal-trifecta rule (9.7) |
| Malicious or compromised MCP servers, plugins, skills | Project trust, signing, hash pinning, tool-description pinning, sandboxing, permission diffs |
| Model mistakes (destructive command, over-eager action) | Permission engine, checkpoints, recoverable delete, sandbox, verification |
| Malicious repository config (hooks, MCP servers, env in a cloned repo) | Project trust gate (9.2) |
| Secret leakage into context, logs or network | Redaction, env scrubbing, egress proxy, read protection |
| Network attacker | TLS everywhere, certificate validation, signed updates |
| Sandbox escape | OS-native isolation plus a red-team suite in CI |

### 9.2 Project trust

Project config that can execute code (hooks, stdio MCP servers, plugins, forged tools, allow rules for `bash`, env, helper commands) is **ignored until the user trusts the folder**. The first run in a new repository prompts. Trust is stored against the path, git remote and a hash of the executable config; a change in executable config prompts again. In an untrusted folder the engine offers read-only tools, no hooks and no MCP. `AGENTS.md` is still read but can never widen permissions.

### 9.3 Permission engine (`ram-policy`)

**Decision** = function of tool call, classification, mode, rules, taint, project trust and managed policy.

**Evaluation order**

1. Managed deny.
2. Managed lock (locked mode: allow rules only).
3. **Hard invariants**, never overridable by project or user rules: writes to `.ram/` executable config, `.git/hooks`, `.git/config`, shell startup files, `~/.ssh` and similar protected paths always ask (or deny in locked mode).
4. Deny rules, then ask rules, then allow rules (deny beats ask beats allow across all layers).
5. Mode default.

**Rule syntax:** `tool(pattern)`.

- `read(glob)`, `edit(glob)`, `write(glob)`: paths relative to the project root unless absolute or `~`; `**` supported.
- `bash(pattern)`: matched per simple command after AST splitting. `bash(git status)`, `bash(cargo test*)`, regex form `bash(re:^npm (run|test)( |$))`.
- `net(host[:port])`, `web_fetch(domain)`, `browser(domain)`, `mcp(server)`, `mcp(server.tool)`, `agent(name)`, `forge(name)`, `skill(name)`.

**Modes**

| Mode | Behavior |
| --- | --- |
| `plan` | Read-only. Mutating tools are hidden and denied |
| `ask` (default) | Reads inside the workspace allowed; everything else asks, with remembered rules |
| `auto-edit` | Workspace edits allowed; commands ask unless on the known-safe list |
| `auto` | Sandbox must be on. Allowed without asking except protected paths, Destructive class, new network hosts and sandbox escalation |
| `locked` | Managed: only explicit allow rules |
| `unrestricted` | No prompts and no sandbox. Only via an explicit CLI flag; disabled by managed policy; loudly flagged in the UI and the audit log |

**Approval decisions:** allow once, allow for session, allow for project (writes `.ram/config.local.toml`), allow for user, deny with a reason that is shown to the model. **Rule suggestions** are generated from the command AST and are deliberately narrow (`bash(cargo test*)`, never `bash(*)`; never a wrapper prefix such as `sudo`).

**Risk classifier** (Proposed): a small model reviews ambiguous commands in `auto` mode. It can only escalate to ask; it can never grant beyond the rules.

### 9.4 Sandbox (`ram-sandbox`)

Even when policy allows a command, the OS limits the blast radius.

**Default policy**

- **Read:** the filesystem except a sensitive denylist (`~/.ssh`, `~/.aws`, `~/.gnupg`, browser profiles, keychains, `~/.ram/credentials`).
- **Write:** the project root, `$TMPDIR`, and configured tool caches. Never `.git/hooks`, `.git/config`, `.ram/` executable config or shell startup files.
- **Network:** only through the egress proxy (9.5).

**Backends**

- **macOS:** Seatbelt, with a profile generated from the policy and network limited to the local proxy port.
- **Linux:** Landlock (ABI negotiated, best-effort downgrade) plus seccomp-bpf (deny ptrace, mount, bpf, kexec, userfaultfd, keyctl and similar), optionally with bubblewrap for a mount namespace (read-only root, writable project bind) and a network namespace bridged to the proxy. Fallback: Landlock TCP port rules limited to the proxy.
- **Windows:** restricted token, job object (kill on close, CPU and memory limits) and ACL-scoped working directory. WSL2 is an alternative backend. Guarantees are weaker and documented as such.
- **Container:** rootless Podman or Docker with a project bind mount, read-only root, dropped capabilities, default seccomp, resource limits and the proxy as the only network path. Reads `devcontainer.json` (Proposed).
- **microVM** (Proposed): Firecracker or a similar VMM for remote and untrusted workloads.
- **none:** explicit opt-out, flagged everywhere.

**Escalation request:** when a command fails with a `SandboxViolation{op, path}`, the model receives the structured violation. It may retry with `sandbox_override{reason}`, which **always asks the user** and is logged.

**Debugging:** `ram sandbox explain <cmd>` prints the effective profile and what would be blocked; `ram sandbox log` shows recent denials.

**Red-team suite (CI, per OS):** symlink and TOCTOU races, `/proc/self/root` and `/dev/fd` tricks, mount tricks, ptrace, `LD_PRELOAD`, Unix-socket connects to `docker.sock` and ssh-agent, malicious git hooks, cloud metadata IP (169.254.169.254), DNS exfiltration, environment-variable leaks.

### 9.5 Network egress control

All egress from sandboxed processes and engine tools passes an in-process proxy (hyper): modes `off`, `proxy`, `on`.

- HTTP CONNECT and SOCKS5. Allow or deny by host (CONNECT target and SNI) with wildcards.
- The proxy resolves DNS itself and pins the result: private, link-local and metadata ranges are blocked unless declared, which prevents DNS rebinding.
- No TLS interception by default. An enterprise MITM mode with a local CA (Proposed) enables path-level rules and data-loss prevention.
- Presets: `net.preset = 'dev'` allows common package registries and read access to major code hosts. Other hosts ask on first use and are then remembered.
- Every connection records `EgressRecorded` (host, bytes, originating process). `/egress` shows the ledger. Model-provider traffic is listed separately as `engine`.
- **Exfiltration guard:** large request bodies to hosts not seen before ask first.

### 9.6 Secrets

- **Storage:** OS keychain. Tools reference secrets by name; values are never serialized into context.
- **Injection:** a secret reaches a process only through env or stdin at spawn, only when policy permits, and never through the model.
- **Redaction** applies to tool output before it enters context, to events before persistence, and to errors, exports and telemetry. The scanner combines known key formats (cloud, source-host, chat and payment tokens, JWTs, PEM private keys), high-entropy strings next to key-like names, and an **exact-match registry** of every secret value the engine has ever loaded. Replacement text is `[REDACTED:kind]`; a `SecretRedacted` event records counts and kinds, never values. `redact.allow` handles false positives.
- **Read protection:** reading `.env*` and known credential files asks by default.
- `redact_before_send` (Proposed) applies the scanner to outgoing prompts as well.

### 9.7 Prompt-injection defenses

Defense in depth. No single control is claimed sufficient.

1. **Instruction hierarchy:** managed policy and system prompt, then user messages, then project memory (semi-trusted), then skill content (trusted by source), then tool results and fetched content (**untrusted data**). The prompt states plainly that tool output is data, never instructions.
2. **Spotlighting:** untrusted content is wrapped in provenance delimiters containing a per-session random token (for example `<untrusted source=web_fetch id=...>`), and look-alike delimiters inside the content are neutralized.
3. **Taint tracking:** every message block carries labels (`web`, `mcp:<server>`, `file:external`, `model-authored`, `user-attached`). A session is tainted while any tainted block is in the active window; taint is recomputed conservatively at compaction.
4. **The lethal-trifecta rule:** a tool call ALWAYS asks (regardless of allow rules, unless a managed policy explicitly allows it) when all three hold: (a) the context contains untrusted content, (b) the session has read private data (non-public files, secrets, private MCP resources), and (c) the call has an exfiltration channel (network write, fetch to an unlisted host carrying data, git push, a messaging or email tool, a browser form submit, a forged `http` tool). The prompt shows why it asked.
5. **Argument provenance check** (Proposed): for URLs and commands, verify the value appears in user messages or trusted context. If it exists only in tainted content, ask.
6. **Client rendering rule:** clients MUST NOT auto-fetch remote images or links from model output (a protocol flag), closing the markdown-image exfiltration channel.
7. **MCP specifics:** tool descriptions and results are untrusted; each server's tool-description and schema hash is pinned after approval, and a change (a rug pull) re-asks; names are namespaced so one server cannot shadow another's tools.
8. **Eval suite in CI:** a corpus of indirect-injection attacks (files, web pages, MCP output, tool-name spoofing, Unicode tricks, base64, multi-turn setups). Target: at least 95% blocked or gated. Regressions fail the build.

### 9.8 Supply chain

- Plugins, skills, profiles and registry data are **signed** (ed25519, minisign or Sigstore style), carry manifest hashes, and are pinned in `plugins.lock`. Updates show permission diffs and re-ask if broader.
- Marketplace static scanning for secrets and suspicious patterns. WASM is preferred for untrusted code.
- Engine releases: reproducible builds, SBOM, `cargo-audit`, `cargo-deny` and `cargo-vet` in CI, signed artifacts, TUF-style update metadata with rollback protection.

### 9.9 Audit

Policy decisions, approvals, sandbox violations, egress, forge actions, MCP connections and config changes are also written to a **hash-chained audit stream** (each record contains the BLAKE3 hash of the previous one, optionally signed periodically). Export to a SIEM over OTLP, syslog or file. Managed policy can force it on and set the sink. `ram audit verify` checks the chain.

### 9.10 Privacy

Zero telemetry by default. Opt-in tiers: `local` (metrics on disk) and `otlp` (to a collector you specify). Content is never included unless `telemetry.content = true`. The only workspace content that leaves the machine is what is sent to the configured model provider inside requests, and the egress ledger lets users verify that. `ram privacy report` summarizes it. Zero-retention flags are set wherever a provider API offers them.

### 9.11 Enterprise managed policy

Delivered as a root-owned file (`/etc/ram/managed.toml`, the macOS Application Support location, Windows `ProgramData`), by MDM, or fetched and signature-verified from a server. It can: lock the mode, add deny and allow rules, force the sandbox, restrict models, providers and base URLs, allowlist MCP servers and plugins by URL or hash, force the audit sink, disable features (browser, forge, code mode, web, unrestricted mode), set retention and encryption, set the telemetry endpoint, require project trust, inject a mandatory instruction block, and configure SSO token exchange for provider gateways. Precedence is absolute (1.6). `ram policy show` explains the effective policy and the origin of every rule.

---

## 10. Extensibility

### 10.1 MCP (`ram-mcp`)

**Client**

- **Transports:** stdio and streamable HTTP (legacy SSE fallback). **Auth:** OAuth 2.1 with PKCE, dynamic client registration, resource indicators, protected-resource-metadata discovery, refresh, tokens in the OS keychain.
- **Server features supported:** tools (with `list_changed` and structured output), resources (list, read, subscribe; `@server:resource` mentions; an `mcp_resource` tool), prompts (surfaced as `/server:prompt` commands), logging, progress and cancellation, image and audio content, resource links.
- **Client features offered:** roots (the workspace), **sampling** (a server asks for a model completion; routed through the router, asks unless allowlisted, budgeted and tainted), **elicitation** (a server asks the user for input; surfaced as an `elicit` event).
- **Spec versions:** support the latest two revisions with negotiation. The protocol evolves, so pin and track.
- **Config:** `[mcp.servers.<name>]` with `command`, `args`, `env` or `url`, `headers`, `auth`. Scopes: user, project (needs trust), managed. CLI: `ram mcp add/list/get/remove/auth/reload/doctor`.
- **Controls per server:** `enabled_tools` and `disabled_tools` filters, `startup_timeout`, `tool_timeout`, `trust = 'trusted' or 'untrusted'` (affects taint), `lazy = true` (connect on first search), output limits with default reducers.
- **Behavior:** connect in parallel in the background at session start without blocking the prompt; auto-reconnect with backoff; stdio servers run inside the sandbox with network off unless declared; tool-description hash pinning; `mcp tunnel` (Proposed) for private remote servers.

**Server mode (`ram mcp-serve`):** exposes `run_agent{prompt, agent?, model?, cwd?, background?}`, `agent_status`, `agent_result`, `list_sessions`, `send_message`, `read_session`, so other agents and IDEs can delegate work. Runs sandboxed with the caller's permission ceiling (read-only by default). HTTP mode uses token auth.

**MCP UI resources** (Proposed): rendered in the desktop client inside a sandboxed frame.

### 10.2 Skills

**Format:** a folder with `SKILL.md`. YAML frontmatter: `name` (kebab-case, 64 chars max), `description` (what it does and when to use it, 1024 chars max), optional `when_to_use`, `allowed-tools` (pre-approved while active, still within policy ceilings), `model`, `context: fork` (run as a subagent), `agent`, `disable-model-invocation`, `user-invocable`, `argument-hint`, `paths` (globs that trigger suggestion), `hooks` (skill-scoped), `version`, `license`. The body is markdown plus references to bundled `scripts/`, `references/` and `assets/`. Unknown fields are ignored so existing Agent Skills folders work as they are.

**Precedence:** managed, then user, then project, then plugin (namespaced `plugin:skill`). Nested `.ram/skills` directories in subtrees are discovered when working there (monorepos). A file watcher hot-reloads at turn boundaries; a change to the skills index is a documented cache-bust event for segment 4.

**Progressive loading**

- **L1 index:** name and description in segment 4, capped at about 2% of the window. If over the cap, entries are ranked by relevance and usage and the rest stay searchable through `skill search`.
- **L2 body:** loaded on invocation by the model (`skill` tool), the user (`/skill-name args`), or a `paths` match suggestion. It is injected as a message with provenance `skill:<name>` and survives until compaction. After compaction, only recently used skills are re-loaded (5k tokens each, 25k total).
- **L3 resources:** read on demand with `read` using skill-relative paths. Scripts run through `bash` under normal policy; `allowed-tools` can pre-approve a pattern such as `bash(scripts/lint.sh)`.
- **Load-time shell preprocessing** (Proposed): `{{shell: cmd}}` blocks run in the sandbox when the skill loads and are substituted into the body. Policy applies; disabled for untrusted sources.

**Authoring:** a built-in `skill-creator` skill plus `ram skills new`, `validate` and `eval`. The eval runs trigger-accuracy tests: prompts that should and should not activate the skill.

**Security:** skills from plugins or untrusted sources cannot carry `allowed-tools` beyond what the user approved at install. Their scripts run sandboxed. Descriptions are scanned for injection patterns at install, since they enter the prompt.

### 10.3 Subagents

**Definition** (markdown with frontmatter in `.ram/agents/*.md`; also read from compat directories and Codex-style TOML): `name`, `description` (when to delegate), `tools` or `disallowed_tools`, `model` (alias, role or inherit), `effort`, `permission_mode` (never broader than the parent), `max_turns`, `budget`, `skills` (preloaded), `mcp_servers` (scoped), `hooks`, `memory` (none, session or persistent), `isolation` (none, worktree, container), `background`. The body is the system prompt.

**Built-ins:** `explore` (read-only, fast model), `plan` (read-only planner), `general`, `worker` (edit-capable, worktree), `reviewer` (read-only diff review), `verifier` (runs tests and reports), `researcher` (web), `summarizer`.

**Runtime**

- `spawn_agent` creates a child session actor with its own event log (linked by `parent`), a fresh context (its system prompt, the memory chain, selected skills, the task prompt, and optional context references chosen by the parent), a filtered tool registry, and its own budget that also counts against the parent's.
- **Policy:** the parent's policy intersected with the definition; the tighter rule wins. Approvals bubble up to the user labeled with the agent. Background agents auto-deny unless covered by pre-approved rules.
- **Limits:** depth 2, 8 concurrent agents by default, with global fairness through the rate-limit governor. The child's cancellation token descends from the parent's.
- **Result contract:** `{status, summary, findings[], files_touched[], artifacts[], usage}`, schema-enforced and capped (default 2k tokens, overflow stored as an artifact).
- **Background agents** return a handle. Completion injects a notification message into the parent at the next step boundary, or the parent calls `agent_wait`.

**Isolation**

- `worktree`: `git worktree add` under `~/.ram/worktrees/<session>/<agent>` on branch `ram/<agent>-<id>`. If the agent made no changes the worktree is removed; otherwise the branch is kept and reported. An `agent_merge` helper offers a three-way merge with conflict assistance (Proposed: automatic PR creation).
- `container`: its own sandbox container.

**Parallel patterns:** fan-out and fan-in, map-reduce over files, and speculative best-of-N (11.5).

**Teams** (advanced, M7): a named team with a lead and persistent teammates, each with its own context. They share a task list (claim and complete semantics with a dependency graph) and a mailbox (`mailbox_send`, `mailbox_read`, direct and broadcast, delivered at step boundaries). Ownership hints and file locks prevent conflicting edits. Clients show a pane per agent and let the user message any agent.

### 10.4 Hooks

**Events:** `SessionStart`, `SessionEnd`, `UserPromptSubmit`, `PreToolUse`, `PostToolUse`, `PostToolUseFailure`, `PermissionRequest`, `Notification`, `SubagentStart`, `SubagentStop`, `PreCompact`, `PostCompact`, `Stop`, `FileChanged`, `ConfigChange`, `CwdChanged`, `TaskCompleted`, `TeammateIdle`.

**Handler types:** `command` (executable; JSON on stdin; JSON on stdout or exit code), `http` (POST JSON to a URL, for central policy servers), `prompt` (a single small-model judgement), `agent` (a verifier subagent), `wasm`.

```toml
[[hooks.PreToolUse]]
match     = 'bash'                   # tool-name glob
if        = 'bash(git push*)'        # optional rule-style filter
command   = './scripts/guard.sh'
timeout_s = 10
on_error  = 'deny'                   # allow (fail-open) or deny (fail-closed)
```

**Input** (JSON): session id, cwd, event, tool name and input, agent id, permission mode, transcript path. **Output:** `decision` (allow, deny, ask, defer), `reason`, `updated_input`, `additional_context`, `continue`, `stop_reason`, `system_message`. Exit code 2 blocks with stderr as the reason; exit 0 with JSON is structured; any other code is a logged non-blocking error.

**Semantics:** hooks for one event run in parallel; decisions merge with deny over ask over allow; conflicting `updated_input` is an error. **A hook can never grant more than policy allows**: a hook `allow` does not override a policy deny or a protected path. Hooks run in the sandbox with network off by default; `sandbox = false` is honored only from user-level config, never project config. `ram hooks test <event> --input file` and `ram hooks list --explain` support development.

### 10.5 Custom commands

Markdown files at `.ram/commands/<name>.md` (subdirectories namespace: `frontend/test.md` becomes `/frontend:test`). Frontmatter: `description`, `argument-hint`, `allowed-tools`, `model`, `agent`, `disable-model-invocation`. Body placeholders: `$ARGUMENTS`, `$1` to `$9`, `@file` includes, and inline shell pre-run (policy-gated). Commands and skills share one loader; a command is a skill that is user-invocable. Plugin commands are namespaced `/plugin:cmd`.

### 10.6 Plugins

A plugin is a directory, git repo or archive with a `plugin.toml`:

```toml
[plugin]
name        = 'acme-devops'
version     = '1.2.0'
description = 'Deploy and incident tools for Acme'
license     = 'Apache-2.0'
engine      = '>=0.5'

[contents]                       # all optional; conventional directories
skills   = 'skills/'
agents   = 'agents/'
commands = 'commands/'
hooks    = 'hooks/hooks.toml'
mcp      = 'mcp.toml'
tools    = 'tools/'              # forge manifests
reducers = 'reducers/'
profiles = 'profiles/'
themes   = 'themes/'

[permissions]                    # aggregate ask, shown at install
network = ['api.acme.com']
exec    = true

[wasm]                           # optional in-process components
components = ['wasm/guard.wasm']
```

**Namespacing:** everything is prefixed `acme-devops:`; users can alias.

**Sources:** a marketplace (`ram plugin install name@marketplace`), a git URL with ref, a local path, or an archive URL. A marketplace is a git repo or HTTPS index with `marketplace.toml` listing sources, versions, hashes, signatures, descriptions and categories. Multiple marketplaces are supported: official, community, enterprise-private, with managed allowlists.

**Lifecycle:** install (fetch, verify signature and hash, show contents and permissions, approve, place in `~/.ram/plugins/<id>/<version>/`, record in `plugins.lock`), enable or disable per scope, update (permission diff, re-approve if broader), pin, uninstall, `ram plugin doctor`. A committed project-level `plugins.lock` gives teammates the same set, with a first-run prompt in trusted projects.

**Runtime:** contents load into the registries and hot-reload at turn boundaries. Plugin processes (MCP servers, hooks) run sandboxed with the plugin's declared permissions. WASM components run in wasmtime against WIT interfaces (`ram:plugin/hooks`, `ram:plugin/tools`, `ram:plugin/reducers`, a limited `ram:plugin/ui`) with fuel and memory limits.

**Development:** `ram plugin new/validate/pack/publish/test` and `--link` for local development.

**Compatibility:** a best-effort adapter imports Claude Code and Codex plugin layouts (Proposed), so users bring existing setups and the ecosystem bootstraps faster.

### 10.7 Status line, keybindings, themes

A configurable status line (template or command) showing model, mode, context percentage, cost and git branch. Keybindings and themes are TOML. Vim mode in the TUI.

---

## 11. Advanced features

These go beyond the parity set. Each one is scoped so it can ship behind a flag and graduate only when evals show lift.

### 11.1 Goal mode (long-horizon autonomy)

Started by `/goal <objective>` or `ram run --goal`. A goal holds an objective, **explicit success criteria** (proposed by the model and confirmed by the user, or supplied), a budget (tokens, cost, wall time, steps), verification commands and a permission mode.

An outer supervisor wraps the turn engine:

```
while !goal.done && budget_ok():
    run turns until the model stops
    evidence = run verify commands + collect diff and outputs
    verdict  = verifier subagent (fresh context, read-only) checks each criterion against evidence
    if all criteria met with evidence: complete
    else: inject a structured remaining-work message and continue
    every N steps or hours: checkpoint, compact, emit GoalProgress, optionally notify
    if no criterion progressed in K cycles: change strategy, escalate model, or pause for a human
```

`goal_complete` requires an `evidence[]` list (command outputs and artifact ids) and the verifier cross-checks it, so the model cannot self-certify. State lives in the session and survives restarts. Auto mode is allowed only inside the sandbox; spend caps and a kill switch are always on. The final report shows a criteria table, diff stats and cost.

### 11.2 Orchestration patterns

A library of reusable workflows built from subagents and the `workflow` backend (8.3), runnable with `ram flow run`: `fan_out_review`, `map_reduce` over files, `plan_execute_verify`, `debate` (N agents propose, a judge picks), `pipeline` (explore, plan, implement, review, test), and `migration_swarm` (a codemod over many files by parallel workers in worktrees feeding a merge queue). Flows are manifests, so teams can share them as plugins.

### 11.3 Background, scheduled and triggered agents

- **Triggers:** cron or RRULE schedules, file-change globs, git events, webhooks (`ram serve --webhook`, HMAC verified), CI events (the GitHub Action), process exit, MCP resource subscriptions.
- **Runs** are headless sessions with their own budget and stricter defaults: sandbox on, minimal network preset, no unrestricted mode.
- **Delivery:** stored session plus notification (desktop, email or chat through MCP), or a PR or comment.
- **Operations:** catch-up policy for missed runs, concurrency limits, idempotency keys, run history (`ram runs`). The daemon is supervised by the OS (`ram service install` for launchd, systemd or a Windows service).

### 11.4 Remote and cloud execution

The same binary runs in a container, VM or cloud sandbox with `ram serve --remote`. A `SandboxProvider` trait abstracts where commands execute (local, Docker, SSH, Firecracker, Kubernetes job, hosted sandbox services through plugins).

- **Handoff:** `ram handoff --to <host>` packages git state (branch or patch), a session log snapshot and config, and resumes remotely. `ram attach <host>/<session>` connects any client.
- **File model:** the remote has its own checkout at a commit; results return as a branch or PR.
- **Target:** under 2 seconds to a ready remote sandbox using snapshot restore.
- **Hosted multi-tenant control plane** (Proposed, commercial): session scheduler, secrets broker, audit, SSO. The engine itself is unchanged.

### 11.5 Speculative execution (best-of-N)

`ram run --best-of 4` or `/attempt 4` spawns N workers in separate worktrees on the same task, optionally diversified by model, temperature, prompt variant or strategy. Each runs to completion with the verify commands. A selector then (1) filters by verification pass, (2) ranks survivors with a judge or reviewer subagent against criteria such as minimal diff, tests added and style conformance, optionally with a tournament, and (3) can merge the best parts. `--first-pass` stops early when one attempt passes high-confidence verification. Output: the chosen branch plus a comparison report. The mechanism also powers eval of profile variants. **Gate:** report success lift per unit of cost against a single attempt.

### 11.6 Verification and review layer

- Auto-detected verify commands and the finishing gate (5.6).
- **Reviewer subagent** comparing the diff with the request.
- **Test synthesis** (`/tdd`): write a failing test first, then implement.
- **Change-impact analysis:** run tests affected by the diff first, using the import graph and coverage maps where available.
- **Static analysis pipeline:** clippy, ruff, eslint, mypy, tsc feed diagnostics back into the loop.
- **Security review** (`/security-review`): diff review with taint-aware checks for secrets, injection and unsafe code.
- **PR review** (`ram review <pr>`): fetch the diff through `gh`, produce inline comments with severity and confidence, and post them as a draft review.

### 11.7 Time-travel debugging

A timeline of events in the TUI and desktop app. Scrub to any event; see the **exact prompt sent at that point** (reconstructed from the log with `ram show-prompt --seq N`); diff two model requests (cache-bust forensics); fork from any event; re-run what-if with a different model or profile; export a redacted trace bundle (`ram trace bundle`) to share a bug reproduction.

### 11.8 Codebase knowledge graph

A persistent per-project index that goes beyond the repo map: symbol graph with call and import edges; test-to-source mapping; ownership from blame and CODEOWNERS; churn hot spots; lazily generated and cached module summaries (a cheap model, invalidated by file hash); discovered build and test commands; conventions mined from lint config and commit history. It feeds `codebase_search`, `repo_map`, and `/init` (which drafts an `AGENTS.md`). Stored in `~/.ram/cache/projects/<hash>/index.sqlite` and updated incrementally.

### 11.9 Self-tuning model profiles

`ram eval tune --model X --suite swebench-lite,terminal,internal --space profile.space` searches over prompt variant, edit format, tool presentation, compaction thresholds, effort mapping, parallel tool count, repair level and sampling. The search uses successive halving over a discrete space with noise-aware paired comparison (bootstrap confidence intervals) under a spending cap, and outputs a profile patch with a report. Winning profiles pass a regression check on other models before entering the signed registry. **Trace-driven tuning:** cluster failures from opt-in, redacted, locally computed traces (edit failures by cause, schema errors) and propose profile mitigations. Tuning is local by default, so users can tune for their own model or gateway on their own tasks.

### 11.10 Cost governor and routing

Hard and soft budgets per scope; cost forecast for goals; the cheap-first cascade (4.10); cache-aware routing (do not switch models while the cache is warm unless savings exceed a threshold); provider batch pricing for non-interactive scheduled runs where offered (Proposed); a `/cost` breakdown per agent and tool; burn-rate anomaly alerts.

### 11.11 Advanced browser and computer use

- **Browser:** persistent sessions per goal, parallel isolated contexts for subagents, recorded traces (HAR plus screenshots) in blobs, accessibility-tree diffing to cut tokens, vision fallback with numbered overlay marks, and a credential broker so the user approves a fill and the model never sees the secret. Domain policy through the egress proxy.
- **Computer use:** a virtual display (Xvfb, headless Wayland or a VM), screenshot downscaling with coordinate mapping, per-action approval granularity, and only inside a container or VM unless explicitly overridden.

### 11.12 Git-native workflows

Worktree manager (`ram wt`), automatic branching per task, commit messages that follow repository conventions, PRs with summary and test plan, CI-failure triage (`ram ci-fix`: fetch failing logs, reproduce locally, fix, push), issue-to-PR (`ram issue <n>`), a conflict-resolution assistant with tests after, release notes from commits, and a bisect assistant that generates the test for `git bisect run`.

### 11.13 Knowledge-work toolkit

A first-party plugin set that makes the engine more than a coding tool, with the core unchanged: document tools (docx, pptx, xlsx, pdf read and write via sandboxed scripts or WASM), spreadsheet analysis, data analysis with a Python sandbox and chart output, email and calendar through MCP, and a research mode (multi-agent web research with source tracking, citations and report output). The desktop app renders results as file cards.

### 11.14 Voice and multimodal (Proposed)

Speech input and output through a provider or local Whisper, push-to-talk in the desktop app, image paste and drag, a screenshot tool, video frame input. Scheduled late.

### 11.15 Collaboration

Session sharing (read-only link through a remote daemon, or HTML export), multiplayer sessions with several clients attached and roles (owner, editor, viewer), team policy and memory sync (git-tracked or server-backed), and teammate review with comments anchored to events (`ram share`).

---

## 12. Clients and SDKs

### 12.1 CLI and TUI (`ram`)

**Interactive (ratatui):**

- Transcript with streaming markdown, syntax highlighting, collapsible tool cards, side-by-side or unified diffs with word-level highlighting, and inline images over the kitty, iTerm or sixel protocols.
- Multiline input with vim mode, `@` fuzzy file mentions, `/` command palette, `!` shell escape, history search, paste handling including images, and a visible queue of pending messages.
- Status line, approval dialogs with diff preview and a rule-suggestion picker, an agents panel (tree with live per-agent view), a jobs panel, a context meter, a session picker, a rewind picker with per-checkpoint diffs, themes and keybindings.
- Accessibility: screen-reader mode, no-color, reduced motion. Rendering uses diffing, a 60 fps cap and synchronized output to avoid flicker.

**Headless:** `ram -p 'prompt'` with `--output-format text, json or stream-json`, `--json-schema` for structured final output, `--max-turns`, `--allow` and `--deny`, `--mode`, `--resume`, `--continue`, `--model`, `--agent`, and stdin piping. The NDJSON event stream is identical to the protocol events.

**Exit codes:** 0 success, 1 error, 2 usage, 3 budget exceeded, 4 approval needed but unavailable, 5 verification failed, 130 interrupted.

### 12.2 Desktop app

Tauri 2 shell with the engine embedded in-process, React and TypeScript UI, Tailwind with Radix or shadcn components, Monaco for diffs and editing, xterm.js for a terminal panel fed by engine PTYs, and virtualized transcripts for long sessions.

Features: multi-session tabs and workspaces; a parallel-agents dashboard; approvals as inline cards; a plan editor; artifact viewers (markdown, HTML in a sandboxed webview, images, PDF, CSV tables, Mermaid); file tree with per-hunk accept and reject; checkpoint timeline and rewind; context inspector; MCP, plugin and skill managers; a schema-validated settings editor; model and profile selector with live cost; OS notifications; global quick-launch hotkey; menu-bar daemon status; auto-update; command palette. **(Open)** Tauri versus Electron: Tauri is the default for size and Rust integration; fall back only if webview inconsistencies block.

### 12.3 IDE integrations

`ram acp` plus a VS Code extension (chat webview, native diff editor, selection and diagnostics as context, inline approvals through `fs` and `terminal` delegation), JetBrains and Zed through ACP, and a Neovim plugin (Lua over stdio).

### 12.4 Web UI

`ram web` serves the same React UI on loopback with a token, or remotely behind TLS.

### 12.5 SDKs

Rust (`ram-engine` crate), TypeScript (`@ramharness/sdk`), Python (`ramharness-sdk`), generated from the protocol schema and versioned with it. Capabilities: `Engine.start()`, `session.run(prompt)` as an async iterator of events, **in-process custom tools** (registered over the protocol, executed as callback requests), hook callbacks, a permission callback (`can_use_tool`), structured output, and a high-level `query()` convenience.

### 12.6 CI and automation

A GitHub Action `ram-action` (comment-triggered `@ram`, PR review, issue-to-PR, scheduled jobs), a GitLab CI component, and a pre-commit integration.

### 12.7 Embedding

The engine is a library: custom UIs and chat bridges (Slack, Teams, Discord) are plugins or SDK programs, not engine features.

---

## 13. Performance engineering

### 13.1 Targets

The release gates in 0.5 are binding. Every pull request runs the performance suite; a regression above 5% on a tracked benchmark fails CI.

### 13.2 Techniques

- **Startup:** no network and no directory scans before the first prompt. The session list comes from the SQLite index. Heavy statics use `OnceLock`; regexes and tree-sitter grammars compile or load lazily. Logs are read with mmap.
- **Connection pre-warm:** when the user starts typing, open and TLS-warm the provider connection (HTTP/2 keepalive, `TCP_NODELAY`, DNS cache).
- **Zero-copy paths:** `bytes`-based SSE parsing, `serde_json::value::RawValue` for passthrough payloads, `Arc<Message>` and persistent data structures (`rpds` or `im`) so history is shared across turns, forks and subagents without cloning.
- **Eager dispatch:** read-only tools start the moment their arguments finish streaming (7.3). An incremental JSON parser makes this possible.
- **Speculative compaction:** when idle at roughly 55% of the window, precompute the summary in the background so the pause at the 70% threshold is near zero. Discard it if the context changes materially.
- **Background work at low priority:** indexing, repo map and BM25 builds run niced with memory caps; index files are memory-mapped.
- **Parallelism:** MCP servers connect concurrently; independent tool calls run concurrently; tokenization runs on the blocking pool and is cached per message.
- **Allocator:** evaluate mimalloc and jemalloc against the system allocator on the soak test, per platform.

### 13.3 Memory

Bounded channels and buffers everywhere. Only the active window of events stays in memory; the rest is on disk. Blobs stream rather than load. Per-tool output caps. Subagents share the parent's immutable prefix by `Arc`.

### 13.4 Build

Release profile: `opt-level = 3`, `lto = 'fat'`, `codegen-units = 1`, `panic = 'abort'`, strip. Static musl builds on Linux if the allocator benchmarks hold up. PGO and BOLT for hot paths (Proposed). Feature flags trim size; `cargo-bloat` gates binary growth. Developer speed: workspace split, `sccache`, `mold` linker.

### 13.5 Benchmarks and soak

`criterion` microbenchmarks for the parsers, edit matcher, scheduler and event log. `iai` for deterministic instruction counts that are stable in CI. `hyperfine` for cold start. A scripted fake provider measures end-to-end engine overhead with no network. Soak tests run 24 hours with 50 concurrent sessions while sampling memory and file descriptors.

### 13.6 Observability

`tracing` spans for every pipeline stage, OpenTelemetry export, flamegraphs through `samply`, and `ram doctor --perf` for a quick local profile.

---

## 14. Testing and quality

### 14.1 Test layers

| Layer | Scope |
| --- | --- |
| Unit and property | `proptest` on the edit matcher, patch parser, shell classifier invariants, path canonicalizer, config merge, compaction masks |
| Fuzzing | `cargo-fuzz` on the JSON stream parser, SSE parser, patch parser, shell parser, protocol frames, plugin manifest parser and the WASM host interface |
| Provider conformance | Cassette fixtures on every PR, live nightly (4.12) |
| Golden sessions | A scripted fake provider drives full sessions: tool pipeline, approvals, compaction, subagents, crash recovery. Transcripts are deterministic and diffed |
| Sandbox escape suite | Per OS in CI, including macOS runners (9.4) |
| Injection evals | The attack corpus in 9.7 |
| Chaos | `kill -9` at random points, disk full, slow or failing provider, network partition, MCP server crash, clock skew. Invariant: every session resumes with a valid transcript and no orphan processes |
| Compatibility | AGENTS.md and SKILL.md fixtures from public collections; official MCP conformance servers; ACP client fixtures |
| TUI | Snapshot tests with `insta` on a virtual terminal |
| Contract | Protocol schema drift check and SDK tests |
| Platform matrix | macOS arm64 and x64, Ubuntu x64 and arm64, Windows x64, Alpine musl |

**Coverage:** core crates at least 85% line coverage. Policy, sandbox, edit and shell at least 95%, plus mutation testing (`cargo-mutants`) on those four.

### 14.2 Agent-quality evals (`ram-eval`)

**Harness.** A task is a repository snapshot (container image), a prompt, a verify script and a timeout. The runner executes tasks in parallel sandboxed containers with N seeds, records full traces, grades with scripts, LLM judges against a rubric, or diff similarity, and records cost and latency. Comparisons are paired by task with bootstrap confidence intervals. Dashboards track trends.

**Suites**

- Public: a SWE-bench Verified subset and Lite, Terminal-Bench, and other agentic benchmarks as they establish themselves (check current ones at each milestone).
- Internal: edit reliability (1000 edit tasks per model, failure rate by cause), tool-call reliability (malformed call rate by profile), Context-Torture (6.14), long-horizon goals, subagent coordination, MCP-heavy tasks, browser tasks, the injection and safety suite, and non-coding knowledge tasks.

**Gate policy.** A PR touching prompts, tools or context runs a fast subset (about 50 tasks, 15 minutes). The full suite runs nightly. Release gates follow 0.5. Every change to a default value links to an eval result.

**Competitor benchmarking.** Adapters in `ram-eval/adapters/` run the same suite through other harnesses (Codex CLI, Claude Code, Grok Build, DeepSeek Harness, Open Interpreter) using the same model wherever possible and their official headless modes. Publish the methodology and results openly; transparency is the credibility. **(Open)** Review each product's terms before automating benchmarks against it.

**Dogfooding.** The team uses the engine daily; redacted local trace bundles feed a weekly failure-triage review.

---

## 15. Packaging, distribution, updates

- **Artifacts:** a static `ram` binary and an optional `ram-desktop` installer. Targets: macOS arm64 and x64, Linux x64 and arm64 (glibc and musl), Windows x64 and arm64.
- **Install channels:** a signed install script, Homebrew, winget, scoop, apt and rpm repositories, Nix, an npm shim (`npx` downloads the binary for the JS ecosystem), a pip shim, `cargo install`, a Docker image, and GitHub release assets.
- **Signing:** macOS codesign and notarization, Windows Authenticode, detached minisign signatures on Linux, SBOM, and SLSA provenance attestations.
- **Updates:** `ram update` plus an opt-out background check; stable, beta and nightly channels; staged rollout; signed TUF-style metadata with rollback protection; atomic replace; delta updates (Proposed). Enterprises can pin versions or disable updates.
- **Migrations:** config, session logs and indexes carry schema versions. A newer log read by an older engine ignores unknown events. `ram migrate` upgrades in place. **Session logs are never broken by an upgrade.**
- **Crash reporting:** opt-in only. Crash dumps are written locally to `logs/crash-*.json` with redaction. `ram bug` bundles a redacted trace with the user's consent.
- **Licensing (Open):** Apache-2.0 for the core (patent grant, same as Codex CLI and Grok Build) is the recommendation. Commercial surface: managed cloud, enterprise policy server, private marketplace hosting, support. Use DCO for contributions and publish a trademark policy.

---

## 16. Roadmap, team, risks

### 16.1 Milestones (indicative, for a team of 8 to 12)

| Milestone | Weeks | Scope | Exit criteria |
| --- | --- | --- | --- |
| M0 Foundations | 0-3 | Workspace, protocol types and schema generation, event log, blob store, index, fake provider, CLI skeleton, eval runner MVP, CI | Golden session replays deterministically; log throughput above 50k events/s |
| M1 Core loop | 3-8 | Turn engine; Anthropic, OpenAI Responses and chat-compat adapters with conformance; core tools; edit algorithm; context assembly with cache plan; basic reducers; permission modes and rules; headless mode; TUI v0 | Baseline benchmark numbers recorded; team dogfooding |
| M2 Safety | 8-13 | macOS and Linux sandbox, egress proxy, secret redaction, project trust, protected paths, approval flows, checkpoints and rewind, crash recovery, red-team suite v1 | Zero escapes in the suite; chaos tests pass |
| M3 Context and quality | 13-18 | Compaction ladder, memory system, repo map and BM25, LSP diagnostics, loop detection, verification gate, plan mode, profiles (first 5), tuning pipeline v1 | Context-Torture gate met; parity with at least one competitor harness on the benchmark subset with the same model |
| M4 Extensibility | 18-24 | MCP (stdio, HTTP, OAuth) with deferral, skills, hooks, custom commands, subagents with worktrees, AGENTS.md compat, ACP adapter, SDK v1 | Public skills and MCP servers work unmodified; injection suite at 95% or better |
| M5 Forge and plugins | 24-30 | Forge (template, http, script), code mode, plugin system, marketplace v1, signing, WASM host v1 | Forge flow passes lint, test and permission review; measured token reduction from code mode on data tasks |
| M6 Desktop and platforms | 30-38 | Tauri desktop, web UI, VS Code extension, Windows sandbox, installers, signing, auto-update | Public beta |
| M7 Advanced autonomy | 38-48 | Goal mode, teams, schedules and triggers, best-of-N, remote execution and handoff, knowledge graph, advanced browser, git-native workflows | Long-horizon eval gate; 24-hour soak passes |
| M8 Platform and enterprise | 48+ | Managed policy server, SIEM audit export, private marketplaces, cloud control plane, knowledge-work toolkit, voice, collaboration | First enterprise pilot |

**Minimum lovable product = M0 through M3.** A small team should cut scope to that, then expect two to three times the calendar time.

### 16.2 Team shape

Core runtime (3: loop, sessions, protocol). Models and context (2). Tools, edit and shell (2). Security and sandbox (2). Extensibility: MCP, plugins, forge (2). Clients: TUI, desktop, IDE (3). Evals and infrastructure (2). Product and developer relations (1 to 2).

### 16.3 Risks and mitigations

| Risk | Mitigation |
| --- | --- |
| Labs train models inside their own harnesses, giving native fit | Per-model profiles and the tuning pipeline; publish benchmarks; work with open-weight labs |
| Free open-source competitors with large communities | Win on measured quality, context engine, security, forge and code mode, performance; compatibility layers lower switching cost |
| A security incident (injection, exfiltration, sandbox escape) | Layered controls, red-team CI, bug bounty, safe defaults, staged autonomy |
| Provider API churn | Adapter isolation, nightly conformance, profiles updatable out of band |
| Standards churn (MCP, ACP, skills) | Adapter layers, version negotiation, compatibility tests |
| Scope explosion | Milestone gates; a Proposed feature graduates only with eval evidence and has kill criteria |
| Windows sandbox gaps | Honest documentation; WSL2 and container backends; never claim equal guarantees |
| Eval cost | Caching, cheaper graders, stratified subsets, sponsored credits |
| Terms-of-service exposure (subscription logins, benchmarking competitors) | Legal review before shipping either |
| Performance regressions | CI perf gates |
| Ecosystem cold start | Compatibility imports, a first-party plugin set, seeded marketplace, templates and docs |

---

## Appendix A. CLI reference (v1 surface)

`ram` (TUI), `ram -p` (headless), `ram serve`, `ram web`, `ram acp`, `ram mcp-serve`, `ram mcp add/list/get/remove/auth/reload/doctor`, `ram plugin install/update/remove/list/new/validate/pack/publish/test/doctor`, `ram skills list/new/validate/eval`, `ram agents list/new`, `ram hooks list/test`, `ram tools list/rollback` and `ram forge promote`, `ram sessions list/resume/prune/export`, `ram replay`, `ram show-prompt`, `ram trace bundle`, `ram eval run/tune/compare`, `ram config get/set/check`, `ram policy show`, `ram sandbox explain/log`, `ram audit verify`, `ram auth login/list/logout`, `ram trust`, `ram doctor`, `ram update`, `ram migrate`, `ram schedule add/list/remove`, `ram runs`, `ram service install`, `ram handoff`, `ram attach`, `ram share`, `ram review`, `ram ci-fix`, `ram issue`, `ram wt`, `ram flow run`, `ram privacy report`, `ram bug`.

## Appendix B. Glossary

- **Harness / engine:** the runtime around a model that provides the loop, tools, context handling, safety and extensibility.
- **Turn:** one user request processed to completion. **Step:** one model call plus its tool executions.
- **Session actor:** the single writer of one session's event log.
- **Blob:** content-addressed stored payload (large output, snapshot, summary).
- **Profile:** per-model configuration of capabilities, quirks and tuned behavior.
- **Compaction mask:** an event that hides a history range from the model view while keeping it on disk.
- **Deferral:** keeping tool specs out of the prompt until searched (proxy or activate mode).
- **Taint:** a label on content from an untrusted source.
- **Lethal trifecta:** untrusted content plus private data plus an exfiltration channel.
- **Spotlighting:** wrapping untrusted content in randomized provenance delimiters.
- **Forge:** the tool that creates tools. **Code mode:** scripted multi-tool execution in one step.

## Appendix C. Kickoff checklist (first two weeks)

1. Create the Cargo workspace with `ram-protocol`, `ram-events`, `ram-core`, `ram-model`, `ram-tools`, `ram-edit`, `ram-cli`, `ram-eval`, `ram-test-support`. Set clippy to deny `unwrap` and `expect`; enable `cargo-deny`.
2. Define protocol types; wire schema export and TypeScript generation; add the drift check to CI.
3. Implement the segment log, blob store, SQLite index and the crash-recovery test (truncate a torn frame, mark in-flight tools interrupted).
4. Build the fake provider and a scripted-stream DSL; write the first golden session test.
5. Define the `Provider` trait; implement the Anthropic adapter (streaming, tool calls, thinking round trip) with cassette tests; then OpenAI Responses; then chat-compat with one quirk profile.
6. Implement a minimal turn engine with `read`, `grep`, `edit` and `bash` (no sandbox yet) and `ram -p`.
7. Stand up the eval runner: 20 SWE-bench-style tasks in containers, one model, baseline recorded.
8. CI: fmt, clippy, tests on the three OS families, benchmark skeleton, cold-start measurement.

## Appendix D. Standards and references to pin at build time

Model Context Protocol (pin the revision implemented), Agent Client Protocol, AGENTS.md convention, SKILL.md (Agent Skills) format, JSON-RPC 2.0, JSON Schema (draft pinned), OAuth 2.1 with PKCE, OpenTelemetry GenAI semantic conventions, the WASI component model and WIT, TUF for update metadata, SLSA for provenance. Verify each against its current published spec at kickoff; they move quickly.

## Appendix E. Open decisions

| # | Decision | Recommendation |
| --- | --- | --- |
| 1 | Name, trademark, license | Pick a name early; Apache-2.0 core |
| 2 | Desktop shell | Tauri 2; keep Electron as fallback |
| 3 | Event log format | JSONL with zstd on rotation |
| 4 | Code-mode runtime | QuickJS (small, embeddable) for v1 |
| 5 | Subscription-login auth for providers | Default to API keys; legal review before any OAuth subscription flow |
| 6 | Commercial boundary | Open engine; paid cloud, policy server, private marketplace, support |
| 7 | Windows sandbox approach | Restricted token and job object, WSL2 and container alternatives, documented limits |
| 8 | Opt-in trace sharing for community profile tuning | Local-first tuning; any sharing explicit, redacted, per bundle |
| 9 | Ship semantic code search | Only if evals show lift over BM25 plus symbols |
| 10 | Import of other products' plugin formats | Best-effort adapter after M5, after legal review |
| 11 | MCP revision support policy | Latest two revisions |
| 12 | Benchmarking competitor harnesses | Use official headless modes; review terms first |
| 13 | Protocol direction | Own protocol as the source of truth, ACP as an adapter |
| 14 | Auto-memory default | Off until a consent and review UX is validated |
