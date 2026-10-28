# ADR 0012 — Cache-stable context, constraint ledger and pure compaction

- **Status:** accepted
- **Date:** 28 October 2026
- **Checkpoint:** C2.5
- **Crates:** `engine/crates/ram-context` (new)
- **Depends on:** ADR 0005 (event log), ADR 0006 (session actor), ADR 0011 (checkpoints)

## Context

The context layer has to satisfy three properties that pull against each other:

1. **Prompt caching.** A provider cache keys on a byte-stable prefix. Any
   timestamp, tool-set change or reordered list in the prefix costs a full
   prompt re-read.
2. **A hard context budget.** Long sessions must shrink. Naive truncation loses
   the user's constraints, which is the one failure a coding agent cannot
   recover from.
3. **Replayability.** A session log that shows a shorter history than the
   transcript is unexplainable unless every reduction is recorded. The existing
   `context.reduced` event kind exists for exactly this reason.

The obvious approach — let the provider summarize when the context is full —
fails all three. A provider call is non-deterministic, can fail at the worst
moment, costs the tokens it is trying to save, and makes the prefix depend on
when the summary happened. The engine also has to work with providers that have
no summarization endpoint.

The fork's existing history is a flat `Vec<TurnMessage>` with no segmentation.
It cannot express "this part is stable" or "this part is volatile", and
truncating it drops user turns silently.

## Decision

### A new crate below the actor

`ram-context` depends on `ram-events` and nothing else from the engine. It does
not depend on `ram-core`, so the actor can depend on it in C2.7 without a cycle,
and the context logic is testable without a provider or a runtime.

### Seven segments, five of them stable

The layout is fixed:

```text
1 system prompt + provider overlay   \
2 tool specs, sorted                  |
3 memory and AGENTS.md chain          |  static prefix, sha256
4 skills index, sorted                |
5 deferred tool index, sorted        /
6 history, append-only
7 volatile: date, cwd, git, plan, notices
```

Segments 1–5 render deterministically. `ContextLayout::prefix_hash` is the
sha256 of their rendered bytes. `with_history` and `with_volatile` never touch
the prefix, so the hash is stable within a turn. Sorting inside the assembler
means a caller cannot change the hash by passing the same tools in a different
order.

A new tool does not edit segment 2. It is added to segment 5 and promoted at
the next turn boundary, which is the only time the prefix is allowed to change.

### The base prompt and the provider overlay are separate

`BASE_SYSTEM_PROMPT` is provider-neutral. `nim_overlay()` carries the
Chat Completions and Nemotron wording and is appended only for the `nim`
profile. The base prompt is the part every provider sees; a vendor token there
would couple the engine to one endpoint and change the prefix for everyone.
A separation test scans the base for vendor tokens and the overlay for their
presence.

### The token ledger keeps estimates and reported usage apart

`estimate_tokens` is four UTF-8 bytes per token, with non-ASCII counted as four
bytes per character. It is deterministic and conservative, and it is used for
budgeting. `TokenLedger::record_usage` stores the provider's exact numbers; the
totals are sums, never estimates. `report` exposes the delta and a tolerance
flag instead of silently correcting the provider. The actor test proves the
totals equal `TurnOutcome::usage` exactly.

### Constraints are indexed; raw text is capped

Every user message becomes a constraint with source `User` and priority
`Critical`. The ledger normalizes text (whitespace collapsed, case folded) for
deduplication, keeps the first wording, upgrades a duplicate to the highest
priority and makes the user source sticky. `retained` orders by priority.

The raw verbatim buffer is separate and capped at 15% of the usable context
(`VERBATIM_PERCENT`). `retention` selects newest-first until the budget is
full. Evicting a raw copy never evicts the constraint. `prune` may drop
low-priority non-user constraints only when the ledger alone would exceed the
usable context; it never drops a user or critical constraint, even over budget.

Fifteen percent is a deliberate split: enough for recent verbatim exchange,
small enough that tool output cannot crowd out the system prompt, memory and
constraints. The ledger is the escape hatch that makes the cap safe.

### Compaction is a pure function with a durable event per reduction

`compact` takes a layout, a history and a ledger and returns a new layout,
history, ledger and a list of reductions. It never calls a provider.

| Tier | Steps |
| --- | --- |
| T0 | thinking eviction, tool-output dedupe, stale tool eviction, raw trim |
| T1 | T0 plus a `SummaryV0` of older turns |
| T2 | T0 plus a hand-off block: summary and constraints |

Every reduction becomes exactly one `ContextReducedEvent` carrying the tier,
kind, item count, token counts and the retained and dropped constraint ids.
`record_all` writes each one through
`SessionLog::append_committed(kinds::CONTEXT_REDUCED, payload)`, the same
write-ahead barrier used for tool starts. A crash between reductions cannot
leave an unexplained shorter history: either the event is durable or the
reduction did not happen.

### Summary v0 is mechanical

`SummaryV0` derives goals, decisions, files, open items, constraints and turns
from the items being evicted. `validate` checks the schema tag, a 16 KiB bound
and control bytes. `build` falls back to a smaller valid summary when the
derived one fails validation, and the fallback is deterministic. There is no
hidden prompt and no model call.

## Alternatives considered

| Alternative | Why not |
| --- | --- |
| let the provider summarize | non-deterministic, can fail, costs context, unavailable on some endpoints, makes the prefix depend on timing |
| keep the flat `Vec<TurnMessage>` | no stable prefix, no place for volatile data, truncation silently drops user turns |
| cap all text at 15% | drops user constraints; the cap must apply to raw text only |
| keep every user message in the raw buffer | unbounded growth; a user paste can exceed the budget alone |
| one event per compaction pass | cannot explain which reduction happened or which constraint was dropped |
| hash the provider's tokenizer output | provider-specific, non-deterministic across versions, and the cache keys on bytes anyway |
| put the `nim` wording in the base prompt | leaks a vendor into every provider and changes the prefix for all of them |
| rewrite the ledger after pruning | loses the dropped ids that the event must name |

## Consequences

- The prefix hash is cheap (sha256 over five rendered segments) and stable. A
  tool-set change is the documented point where it moves.
- The raw buffer is bounded by construction; `raw_tokens <= raw_budget` is an
  invariant of `retention` and is asserted after compaction.
- User constraints survive every tier. The ledger can exceed the usable context
  when the user has written more protected text than fits; that is intentional,
  and `prune` reports what it dropped.
- Every reduction has a matching durable event. Replay can reconstruct why the
  visible history is shorter than the transcript.
- Summary v0 is reproducible and free, but it cannot paraphrase. A future
  summary v1 may add a model-assisted path behind the same schema and fallback.
- `estimate_tokens` is a heuristic. A large `report.delta` is a signal to
  improve the estimator, not a reason to change the provider's number.
- The context engine is not wired into the actor yet. `compact` and
  `record_all` are the seam; the turn loop, scheduler, policy and checkpoint
  calls land in C2.7.
- Memory discovery is deterministic and bounded, but a symlinked `AGENTS.md`
  is followed. Path confinement for memory belongs with the tool-plane path
  policy, not this crate.
