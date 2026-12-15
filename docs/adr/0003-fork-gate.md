# ADR 0003 — Keep the Codex fork and refactor it into the ramharness kernel

- **Status:** accepted
- **Date:** 24 October 2026
- **Checkpoint:** C0.7
- **Signed off by:** suyashkrishangarg, 24 October 2026
- **Base:** Codex CLI `f970f4be6783428af0d39527102917a5305c71d7`
- **Report:** `docs/fork-gate/report.md`
- **Metrics:** `docs/fork-gate/metrics.json`

## Context

Phase 0 had to decide whether the pinned Codex CLI fork is a viable base for the
ramharness or whether to fall back to a new Rust kernel plus vendored
Apache-2.0 sandbox, protocol and MCP crates.

The evidence gathered in Phase 0:

- C0.2: the unmodified fork builds on Windows 11 and completes a headless task.
- C0.3: the Chat Completions wire path is restored in the fork (ADR 0001); text
  and tool calls round-trip.
- C0.4: the built-in `nim` provider reaches NVIDIA NIM, executes a real tool
  call and falls back from Super to Lightning (ADR 0002).
- C0.5: MXC ProcessContainer runs unprivileged, with a writable root, read-only
  roots and structured write denials.
- C0.6: the Harness Lab runs 20 tasks through ramharness, Codex and Claude Code on
  the same NIM model; 55/60 passed, with traces and a gateway translation log.

The cost side: the fork is 2,146,686 Rust lines in 168 packages, of which
1,150,150 lines are production code outside test files. `codex-core` alone is
473,372 lines (149,118 production), has 83 internal dependencies and is used by
29 workspace crates. The coupled layers are the OpenAI model catalogue, context
and prompts, the Codex-shaped plugin marketplace, and the session history.

## Decision

Keep the fork and refactor it into the ramharness seam kernel. Do not replace it with
a new kernel in Phase 0.

Approval is conditional on five rules:

1. C1.1 defines an engine allowlist and prunes TUI, cloud, guardian, voice,
   realtime, marketplace and other product surface before rebranding.
2. The model seam keeps `ResponseItem` inside the model/protocol boundary;
   ramharness event types are defined in C1.2–C1.3.
3. The context layer is replaced, not inherited: no OpenAI prompt or guardian
   fragment becomes a ramharness default.
4. Policy wraps the existing sandbox and MXC code behind one enforcement point
   that every tool dispatch passes through.
5. The fallback triggers in `docs/fork-gate/report.md` §6 are reviewed at C1.4.
   If one fires, the owner decides whether to fall back.

## Consequences

Positive:

- ramharness keeps the expensive platform work: MXC and platform sandboxes, process
  supervision, tools, MCP, code mode and protocol shapes.
- Phase 1 stays on its 6–8 week plan, with an estimated 8–10 weeks for the first
  headless agent including pruning and seams.
- Fork changes remain patch-based and documented; upstream is pinned, not
  tracked.

Negative:

- The engine inherits a large, product-shaped codebase and must delete roughly
  400–500k lines of surface over Phases 1–3.
- The session and context layers are coupled to Codex types and prompts and will
  take the largest share of refactoring effort.
- Upstream security fixes must be cherry-picked as patches.

## Alternatives considered

- **New Rust kernel plus vendored sandbox/protocol/MCP crates.** Cleaner by
  construction, but an estimated 20–28 weeks to the first headless agent and
  34–44 weeks to Phase 3 parity, because the sandbox, exec, tool and MCP
  integrations would be rebuilt. Rejected for Phase 0; retained as the fallback
  if a trigger fires.
- **Keep the fork without a seam refactor.** Rejected: it would inherit the
  OpenAI model, prompt and plugin assumptions and fail the ramharness architecture.
- **Fork a smaller harness (Goose, OpenCode).** Rejected earlier: neither
  provides MXC plus the same sandbox and protocol leverage.

## References

- `docs/fork-gate/report.md`
- `docs/fork-gate/metrics.json`
- `docs/adr/0001-chat-completions-wire.md`
- `docs/adr/0002-nim-provider.md`
- `PROGRESS.md` §7–§11
