# ADR 0005 — Event log, protocol and the GA cut ladder

- **Status:** accepted
- **Date:** 25 October 2026
- **Checkpoint:** C1.2
- **Owner decisions:** C1.2 report, 25 October 2026
- **Crates:** `engine/crates/ram-events`, `engine/crates/ram-protocol`
- **Engine tap:** `engine/exec/src/ramharness_events.rs`

## Context

C1.1 produced a buildable, rebranded workspace with an event envelope and a
single-file JSONL sketch. C1.2 has to make the log durable enough to resume a
crashed session, versioned enough to evolve without breaking replay, and
connected to the *real* `ramharness exec` pipeline rather than a side demo. The
owner's C1.2 report raised four risks:

1. The event log was not on the engine's actual pipeline.
2. The program scope was too broad to reach GA in a reasonable time.
3. Provider-specific fixes could leak into the base system prompt.
4. Verbatim context could grow without bound.

This ADR records the C1.2 decisions and the resolutions to risks 2–4. Risk 1
is resolved by the implementation itself (see "Engine tap").

## Decision

### Storage layout

Segments are the source of truth. One session owns one directory:

```text
$RAMHARNESS_HOME/ram-events/
  index.db                       SQLite (WAL) session index
  <session_id>/
    seg-000001.raml              append-only JSONL frames
    seg-000002.raml.zst          rotated, zstd-compressed
    blobs/<hex[0..2]>/<hex>      BLAKE3 content-addressed payloads
```

- **Rotation** at 64 MB. The raw segment is compressed to `.zst`, fsynced, and
  only then is the raw file removed, so a crash leaves at worst both copies
  (the compressed one wins on replay).
- **Blob offload** above 8 KB keeps large tool outputs out of the hot log. The
  envelope keeps a `$blob` marker plus a BLAKE3 hash and size; replay resolves
  the payload and verifies the hash, rejecting missing or truncated blobs.
- **Group commit** batches appends. Canonical events (`turn.started`,
  `turn.completed`, `item.started`, `item.completed`, session lifecycle,
  server requests, lag gaps) call `sync()` before the tap returns, so a turn
  barrier is durable. Stream deltas ride the buffer.
- **Torn-tail recovery** scans frames, stops at the first incomplete or invalid
  frame, truncates the file back to the last valid byte, appends a durable
  `log.recovered` event naming the discarded bytes, and emits
  `tool.interrupted` for every `item.started` that never completed.

### Envelope v1.1

`schema_version`, `event_uid` (UUIDv7), `session_id`, `agent_id`, monotonic
`seq` per session, `recorded_at_ms`, `kind`, `payload` and optional `blobs`.
`session_id`, `agent_id` and `blobs` carry serde defaults so the committed
C1.1 corpus in `crates/ram-events/testdata/c1.1/` still replays. A future major
version is rejected; a future minor version is accepted.

Event kinds are canonical where the engine reasons about them (`turn.*`,
`item.*`, `session.*`, `log.recovered`, `server.request`, `event.lagged`,
`tool.interrupted`, `context.reduced`). Every other fork notification keeps its
upstream wire method, which keeps the log honest without a giant mapping table.
`thread/compacted` maps to `context.reduced` so the C2 compaction work has a
durable audit trail.

### Session index

`index.db` is a SQLite database in WAL mode with `synchronous=NORMAL`. It is
auxiliary: a crash may lose the newest row update but never an event, and the
index can be rebuilt from segments. Writes go through `IndexWriter`, a
dedicated background thread with a current-thread Tokio runtime and an
unbounded channel, so SQLite never blocks the model loop. Sessions are marked
`open`, `closed` or `interrupted`; dropping an unfinished tap writes
`session.ended` with `interrupted` and updates the row.

`ramharness sessions` reads the index. `ramharness log <session-id> [--full]` replays the
segment through the same recovery path and rejects session ids that could
escape the root.

### Protocol

`ram-protocol` is the canonical vocabulary:

- JSON-RPC 2.0 request, response and notification types.
- An append-only error registry: the five standard codes plus
  `engine_unavailable`, `policy_denied` and `cancelled`.
- `Hello`/`Welcome` capabilities and `negotiate_handshake`: same major is
  required, the lower minor wins.
- A committed JSON Schema with a drift check, so a wire change without a schema
  update fails CI.

`codex-app-server` remains an internal translation bridge behind `codex-exec`.
The engine's outside-in seam is `codex-exec → ram-events`, never the reverse.
A dependency-fence test in `ramharness-cli` asserts that every `ram-*` crate except
the binary crate has no fork dependency and no `codex_` reference in its
sources.

### Risk 1 — tap the real pipeline

`EventTap` opens before the first turn in `run_exec_session`, records every
`ServerNotification` (including subagent threads and events the human/JSON
processors filter out), records server-to-client requests, records lag gaps,
and writes a terminal `session.ended` on both the success and error paths.
The C1.2 end-to-end run against NIM produced 21 monotonic events, a 10.6 KB
segment, a `closed` index row and a replayable transcript.

The compile fence for unused product modules (remote telemetry, marketplace
install, ChatGPT web-login auth) is delivered as the dependency-fence test plus
a documented cfg-gating plan. A mass `cfg`-gate of `core` was rejected as too
risky for the value at this checkpoint.

### Risk 2 — GA Cut Ladder

GA is capped at Tier 0:

| Tier | Scope | Phases | Rule |
| --- | --- | --- | --- |
| 0 — GA | turn loop, event log, MXC, atomic patch, scheduler, context, RAG v1, security, CLI/daemon, recovery | 1–3, then C8.1–C8.6 | must ship and be tested |
| 1 — post-GA | teams/swarms, worktrees/containers, MCP/skills/hooks, Forge/QuickJS, goals/schedules/remote, browser/computer use | 4–7 | deferred; keep seams only |
| 2 — later | TUI, desktop, web, IDE | 9 | not in the program |

Phase 8 now enters from the Phase 3 gate. Phases 4–7 stay in `Phases.md` for
traceability but do not gate GA. Pulling Tier 1 work forward needs owner
approval and a written scope trade.

### Risk 3 — base prompt vs provider overlay

The Base System Prompt stays provider-neutral. Provider-specific guidance
(Nemotron reasoning/stream quirks, tool-call formatting, token limits) lives
only in the `nim` Provider Profile Overlay. C2.5 adds a separation test that
fails if provider-specific text appears in the base layer.

### Risk 4 — bounded verbatim context

C2.5 replaces unbounded verbatim retention with a Prioritized Constraint
Ledger:

- constraints are indexed, deduplicated and priority-ordered;
- the raw verbatim buffer is capped at 15% of usable context;
- every reduction emits a durable `context.reduced` event naming retained and
  dropped constraint ids, so replay explains a shorter visible history.

## Consequences

Positive:

- A crashed session leaves a replayable prefix and an explicit interruption
  record instead of a corrupt log.
- Large outputs do not inflate the hot path; the index stays off it.
- Wire changes are versioned, negotiated and schema-checked.
- The engine's dependency direction is enforced by a test, not convention.
- GA scope is written down, so Tier 1 work cannot silently delay the engine.

Negative:

- Two storage systems (segments + SQLite) must agree; segments win, and the
  index is rebuildable.
- Unmapped notifications carry fork wire names in the log until a later
  canonicalization pass.
- The compile fence is a test and a plan, not yet a physical prune of
  `codex-core`-linked product modules.
- A major schema bump still requires a migration or a replay shim.

## Alternatives considered

- **Single JSONL file per session.** Rejected: no rotation, no compression and
  recovery rewrites the whole file.
- **SQLite as the event store.** Rejected: the append path would pay for
  transactions and the log would stop being a simple, inspectable artifact.
- **Index on the append path.** Rejected: a slow disk would stall the model
  loop; the index is auxiliary.
- **Canonicalize every notification now.** Rejected: a large mapping table with
  no consumer yet; keep stable kinds and preserve the wire method.
- **Mass cfg-gate of product modules in C1.2.** Rejected: high regression risk
  in `codex-core` for a boundary already enforced by the dependency test.

## References

- `engine/crates/ram-events/src/segment.rs`
- `engine/crates/ram-events/src/blob.rs`
- `engine/crates/ram-events/src/index.rs`
- `engine/crates/ram-protocol/src/jsonrpc.rs`
- `engine/crates/ram-protocol/src/schema.rs`
- `engine/exec/src/ramharness_events.rs`
- `engine/crates/ram-cli/src/main.rs`
- `Phases.md` §3.1 (GA Cut Ladder), §3.2 (report resolutions)
- `PROGRESS.md` §14
