# ADR 0020 — Subagents through the `task` tool

**Version:** 1.0
**Date:** 16 December 2026
**Status:** Accepted (owner direction: Claude Code features, subagents)
**Owner:** Suyash

## Context

Claude Code's Task tool lets the model hand a self-contained job to a fresh agent. The job's
searching and reading stays out of the parent's context, and several jobs run at once. The
harness had every part a child needs: the actor, the per-session provider build
(`ProviderSpec::build_for`) and the external-tool seam from ADR 0019. What it lacked was a tool
that starts a child.

## Decision

- **One tool, `task {description?, prompt}`, from `ram-server::subagent::Subagents`.** It
  implements `ExternalTools`. `build_for` adds it when `AgentOptions.subagents` names a
  sessions root and the parent's id. The server sets that for every session it builds; the
  `chat` profile has no tools, so it gets no `task`.
- **A child is a full session.**
  - It gets its own event log under the same root, named `<parent>-task-<n>`. Ids already on
    disk are skipped, so a resumed parent never reopens an old child.
  - It gets the parent's provider, routing, profile, permission mode, trust, approver and
    checkpoints.
  - Its context is fresh: it holds only the prompt.
  - Model-visible iff logged holds on both sides: the child's log records everything it did, and
    the parent's log records the child's final answer as the tool result, followed by a
    `[subagent session <id>]` note that points to the child's log.
- **Children cannot start subagents.** Their options have `subagents = None`, so recursion is
  impossible.
- **No policy or checkpoint on the delegation itself.** `policy_class` returns `None`. The
  child's own calls go through the same policy and checkpoints as the parent's.
- **Parallel by default.** External calls in one step already run in a `JoinSet` (ADR 0019). A
  child may run for up to 900 s (`SUBAGENT_TIMEOUT`, the per-source `timeout`).
- **A brief opens every child prompt (`BRIEF`).** It tells the child that its final reply is all
  the parent will see, and asks it to quote exact values, names and paths.

## Evidence

- `ram-server/tests/subagents.rs` uses a scripted SSE model. The parent starts two tasks in one
  step and gets its final answer.
  - Both child logs exist.
  - The parent's request offers `task` and the children's requests do not.
  - The parent's last request carries both children's answers and the session notes.
- **Live (16 December 2026).** The workspace holds `alpha/` and `beta/`, three files each, with
  one `CODE:` line hidden in each folder. The prompt asks the agent to start two subagents in one
  step and report both codes.

  | Model | Before the brief | With the brief |
  | --- | --- | --- |
  | NIM Qwen 4 (`qwen/qwen4-35b-a3b`) | correct, 11.0 s | correct |
  | raminfer Qwen3.5-2B Q8 | wrong beta code | correct in 3/3 runs (run in parallel on one root) |

  Both models issued the two calls in one step. In the failed 2B run before the brief, the beta
  child's grep output held `BETA-3366`, but its final reply said only "Found it in `beta/l3.txt`
  at line 2." The parent then made up `CODE: CODE:`. The brief fixed this.

## Consequences

- Children show up in the session list as ordinary sessions, under their `-task-<n>` ids.
- Two children may edit the same file. The tool's description asks the model to give parallel
  tasks work on separate files; nothing enforces it. Worktree isolation is planned with the
  background-task work.
- Not done yet:
  - Named agent types with their own prompt, tools and model, like Claude Code's
    `.claude/agents`.
  - A per-child model route, for example a cheap local child under a cloud parent.
  - Streaming a child's progress to the parent's clients.
