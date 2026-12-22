# Context v1 — C2.5

> **Removed on 23 December 2026 ([ADR 0063](adr/0063-one-context-path.md)).** This describes a prototype
> that no session ever ran. The agent loop does this work (`ram-agent`: `agent_loop.rs`,
> `compact.rs`). Only the reading of `AGENTS.md` and `CLAUDE.md` (`MemoryChain`) stays in `ram-context`.

- **Status:** done
- **Date:** 28 October 2026
- **Checkpoint:** C2.5 — context v1
- **Crate:** `engine/crates/ram-context`
- **Entry points:** `ContextLayout`, `TokenLedger`, `ConstraintLedger`,
  `compact`, `PromptComposer`, `MemoryChain`
- **Tests:** `engine/crates/ram-context/src/*.rs` (unit),
  `engine/crates/ram-context/tests/context.rs` (integration),
  `engine/crates/ram-core/tests/context_ledger.rs` (provider usage)
- **Decision record:** ADR 0012

## 1. Seven segments

The layout is a fixed list. Segments 1–5 are the static prefix; 6 and 7 change
every turn.

| # | Segment | Contents | Changes |
| --- | --- | --- | --- |
| 1 | `SystemPrompt` | base prompt plus a provider profile overlay | at a profile change |
| 2 | `ToolSpecs` | built-in tool name and description, sorted by name | at a tool-set change |
| 3 | `Memory` | the `AGENTS.md` chain and workspace memory | at a memory change |
| 4 | `SkillsIndex` | skill names, sorted | at a skills change |
| 5 | `DeferredTools` | deferred tool names, sorted | at a deferral change |
| 6 | `History` | conversation items, append-only and compacted | every turn |
| 7 | `Volatile` | date, cwd, git state, plan, notices | every turn |

`ContextLayout::assemble` sorts tool specs, skills and deferred tools before it
renders, so input order cannot change the bytes. `render_segment` trims trailing
whitespace and writes `## <title>\n<content>\n`, so the serialization is
deterministic. A new tool never edits segment 2; it is deferred to segment 5
until the next turn boundary.

## 2. Prefix hash

```text
segments 1..=5 -- render --> bytes -- sha256 --> prefix_hash (hex)
```

`ContextLayout::prefix_hash` is the identity a provider prompt cache keys on.
`with_history` and `with_volatile` replace segments 6 and 7 only, so the hash is
stable within a turn. The integration test changes both and asserts the hash is
unchanged; changing a tool description changes it.

## 3. Token ledger

Two numbers are kept apart:

- **Estimate.** `estimate_tokens` counts four UTF-8 bytes per token, and each
  non-ASCII character as four bytes, rounding up. It is deterministic, needs no
  provider and is used for budgeting.
- **Reported.** `TokenLedger::record_usage` stores the provider's
  `input_tokens` and `output_tokens` exactly. `total_input` and `total_output`
  are saturating sums, never estimates.

The reported side is authoritative. `TokenLedger::report` compares the last
estimate with the last reported input and sets `within_tolerance` when the
delta is inside 20% (or 64 tokens). A large delta means the estimator is wrong
for the current text; it never rewrites the provider's number.

`ram-core/tests/context_ledger.rs` runs two scripted provider turns with usage
`(17, 5)` and `(23, 11)` and proves the ledger totals are exactly `(40, 16)`.

## 4. The Prioritized Constraint Ledger

Every user message is a constraint with source `User` and priority `Critical`.
A caller may also add `System`, `Memory` or `Tool` constraints at any priority.

- **Index.** The key is the text with whitespace collapsed and case folded.
  A duplicate returns the existing id.
- **Deduplication.** The first wording wins. A later duplicate upgrades the
  priority to the highest seen, keeps the earliest turn, and makes the source
  `User` if any copy came from the user.
- **Ordering.** `retained` sorts by priority (critical, high, normal, low) and
  then by id.
- **Protection.** `prune` may drop low-priority non-user constraints only when
  the ledger alone would exceed the usable context. It never drops a user
  constraint or a critical one, even when the retained set stays over budget.
- **Raw buffer.** `retention` selects raw items newest-first, skipping any
  that would overflow, until no more fit the budget. The budget is
  `usable * 15 / 100`, at least one token when usable is non-zero.
  `raw_tokens` can never exceed it. Evicting a raw copy does not evict the
  constraint, which lives in the ledger.

The 15% cap is on raw verbatim text, not on the ledger. That is what lets a
user constraint survive a context that is almost entirely tool output.

## 5. Compaction ladder

`compact` is a pure function of the layout, the history and the ledger. It
never calls a provider: a provider summary would be non-deterministic, could
fail, and would consume the context it is trying to save.

| Tier | Steps |
| --- | --- |
| T0 | thinking eviction, tool-output dedupe, stale tool eviction, raw trim |
| T1 | T0 plus a `SummaryV0` of older turns |
| T2 | T0 plus a hand-off block: summary, constraints and user text |

- **Thinking eviction** removes model reasoning from the raw buffer.
- **Tool-output dedupe** keeps the newest item for each `output_hash`.
- **Stale tool eviction** drops tool output older than the last three turns.
- **Raw trim** drops the oldest raw items until the 15% budget holds.
- **Summary** replaces everything older than the last two turns with one system
  item whose text is `SummaryV0::render`.
- **Hand-off** replaces the whole history with one system item containing the
  summary and `## Constraints`; the raw buffer becomes empty.
- **Constraint prune** drops only unprotected constraints, lowest priority
  first.

Every step appends one `Reduction` with a kind, item count, estimated tokens and
detail. `CompactionOutcome::events_match_reductions` proves the mapping is
one-to-one, and `record_all` writes every event through
`SessionLog::append_committed(ram_events::kinds::CONTEXT_REDUCED, payload)`, the
write-ahead barrier. Each payload names the retained and dropped constraint ids,
the tier, the kind and the token counts before and after.

## 6. Summary v0

`SUMMARY_SCHEMA = "ramharness.summary.v0"`. A summary carries goals, decisions,
files, open items, constraints and turns. `from_history` derives it
mechanically:

- user text becomes a goal;
- assistant text becomes a decision, and backtick-quoted paths become files;
- constraints come from the ledger;
- turns are deduplicated and sorted.

`validate` checks the schema, a 16 KiB character bound and the absence of
control bytes. `build` falls back to `fallback` when validation fails, and the
fallback is deterministic for the same input. `parse` is the JSON round-trip.
There is no hidden model call and no free-form prompt in the summary.

## 7. Base prompt and provider overlay

`BASE_SYSTEM_PROMPT` is provider-neutral. `PromptComposer::new("nim")` appends
`nim_overlay()`; every other provider gets the base alone. The overlay carries
the Chat Completions and Nemotron wording.

The separation test scans the base prompt for `nemotron`, `nvidia`, `openai`,
`chat completions` and the standalone word `nim`, and asserts the overlay
contains them. A second test asserts every provider's prompt starts with the
same base bytes.

## 8. Memory chain

`MemoryChain::discover(workspace, cwd)` walks from `cwd` up to the workspace
root, then reverses, so `AGENTS.md` files render root-to-cwd: a nested file is
more specific and comes later. The workspace memory file, `.ramharness/memory.md`,
is appended last. A `cwd` outside the workspace is refused.

Each file is read up to `MAX_MEMORY_BYTES` (32 KiB), truncated at a character
boundary and marked `truncated`. `MemoryStore` reads and atomically replaces the
workspace memory file and refuses an oversized write.

## 9. Evidence

`cargo test -p ram-context --offline`: **57 tests, 0 failed**
(46 unit, 11 integration). `cargo test -p ram-core --test context_ledger`:
**1 test, 0 failed**.

| Criterion | Result |
| --- | --- |
| Prefix hash is stable within a turn | **Met.** `the_prefix_hash_is_stable_within_a_turn` changes history and volatile data and gets the same hash; reordering tool specs and skills also keeps it; changing a tool description changes it |
| Constraint retention test passes | **Met.** `every_tier_retains_user_and_critical_constraints` runs T0, T1 and T2 over eight large user turns and proves the user and critical constraints remain while the low-priority note is pruned |
| Token ledger matches provider usage | **Met.** `the_token_ledger_matches_provider_usage_exactly` runs two real actor turns through `FakeProvider` and asserts totals `(40, 16)` with no rounding |
| Compaction never drops a user constraint | **Met.** The same retention test plus the ledger unit tests `a_user_constraint_survives_pruning` and `a_critical_constraint_survives_pruning`; user and critical constraints are protected even over budget |
| No provider-specific text in the base prompt | **Met.** `the_base_prompt_has_no_provider_specific_text` scans the base for vendor tokens and proves the overlay has them |
| Raw buffer never exceeds 15% | **Met.** `the_raw_verbatim_buffer_stays_under_fifteen_percent` uses a 1000-token context, asserts a 150-token budget, and asserts `raw_tokens <= raw_budget` after twenty 400-byte turns; `raw_retention_never_exceeds_the_budget` covers the ledger primitive |
| Every reduction has a matching `ContextReduced` event | **Met.** `every_reduction_has_one_durable_event` compacts a history with thinking, duplicate tool output, stale tool output and a huge turn, records the events through a real `SessionLog`, replays the session and matches every event's kind, tier, item count and token count to its reduction; retained ids are present and dropped ids are empty |

## 10. Limits

- The context engine is not yet driven by the `ram-core` actor. `compact` is a
  pure function and `record_all` is the durable writer; the turn loop calls them
  in C2.7, together with the scheduler, policy and checkpoint wiring.
- There is no provider-side summarization. Summary v0 is mechanical by design,
  so it is deterministic and cheap, but it cannot paraphrase a long design
  discussion the way a model would.
- `estimate_tokens` is a heuristic. It is intentionally conservative for
  non-ASCII text, and `TokenLedger::report` exposes a large delta instead of
  silently correcting it.
- A memory file over 32 KiB is truncated, not rejected. The chain reads
  `AGENTS.md` and `.ramharness/memory.md` only; it does not follow a chain outside
  the workspace, but it also does not resolve a symlinked `AGENTS.md` to prove
  its target stays inside.
- The ledger is rebuilt from the history passed to `compact`. Constraints that
  a caller wants to keep outside the visible history must be passed in the
  ledger.
- There is no cross-session memory store beyond the workspace file, and no
  pruning or retention policy for old summaries. Those belong with the session
  store before GA.
- The prefix hash covers the rendered bytes, not the provider's tokenizer. Two
  layouts that differ only in trailing whitespace render identically, which is
  intended.
