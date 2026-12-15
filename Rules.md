# Rules — ramharness

**Version:** 1.0
**Date:** 24 October 2026
**Status:** Binding for every AI and human contributor
**Related:** PRD.md, Architecture.md, Phases.md, PROGRESS.md

---

## 1. Prime directive

Build the engine phase by phase, checkpoint by checkpoint. Do not skip a gate, do not invent progress, and do not trade correctness for speed.

The order is:

**read context -> plan -> implement -> test -> measure -> commit -> update PROGRESS -> report.**

If a rule conflicts with a direct instruction from the owner, the owner wins. If a rule conflicts with safety or a platform limitation, stop and report.

## 2. Session start protocol

At the start of every session:

1. Read PROGRESS.md.
2. Read the current phase and checkpoint in Phases.md.
3. Read the relevant section of Architecture.md and Rules.md.
4. Run scripts/check-ready.ps1 if the environment is in doubt.
5. Run trail status. If the code graph has nodes, use Trail before grepping:
   - trail map for orientation,
   - trail ask "<task>" --source for context,
   - trail skeleton <file> for API surfaces,
   - trail callers <symbol> for call edges,
   - trail build after large code changes.
6. Confirm the current checkpoint and its acceptance criteria.

Do not start work without identifying the checkpoint id.

## 3. Phase and checkpoint rules

- One checkpoint at a time. No parallel coding across checkpoints unless explicitly planned.
- A checkpoint is done only when every acceptance criterion is met and recorded in PROGRESS.md.
- A phase gate cannot be signed off while any checkpoint in the phase is red.
- If a checkpoint is blocked, record the blocker in PROGRESS.md and ask the owner.
- Do not mark a checkpoint complete because the code compiles. Tests and measurements are required.
- Do not start the next phase to avoid a hard problem in the current phase.

## 4. Git rules

- Commit at every completed checkpoint, with a message that names the checkpoint.
- Keep commits small and coherent.
- Do not force-push main.
- Do not rewrite published history.
- Do not commit secrets, .env.local, vendor/codex, target/, node_modules or Trail cache.
- Run git status before every commit.
- Push after a clean checkpoint unless the owner says otherwise.
- Use the current private repo: https://github.com/suyashkrishangarg/ramharness.
- Preserve Apache-2.0, NOTICE and Codex attribution when forking.
- Do not delete user changes to resolve a conflict. Ask.

## 5. Secrets rules

- The NIM key lives only in .env.local, which is gitignored and user-ACL protected.
- Never print, echo, log or commit the key.
- Never place a key in a command that is committed, a screenshot, a trace or a benchmark artifact.
- Redact Authorization headers in Harness Lab traces.
- Rotate the key after the development phase or after any suspected exposure.
- If a secret is committed, stop, rotate it, and remove it from history.

## 6. Model and provider rules

- NIM is for testing and development only.
- Production providers are OpenAI, Anthropic, Google, OpenAI-compatible and local.
- Do not hard-code a model name in a consumer. Put it in a profile.
- Do not add a provider without an adapter contract test.
- Do not change a default model without a Harness Lab result.
- NIM Super is preferred when healthy, but the health probe may fall back to Lightning. Never assume Super is working.
- Do not silently retry through rate limits and report inflated latency.

## 7. Codex fork rules

- Pin the fork commit and record it.
- Keep the sandbox, protocol, tools, MCP, code mode and subagent runtime unless there is a written reason to replace them.
- Replace the model, context, policy and plugin layers behind ramharness seams.
- Restore the Chat Completions wire path; do not put a gateway in the engine path for NIM.
- Do not track upstream continuously. Cherry-pick security fixes only.
- Do not copy OpenAI branding, prompts or proprietary content beyond the Apache-2.0 code.
- Record every fork-level change in an ADR and in PROGRESS.md.

## 8. Sandbox and security rules

- Every tool call passes the policy engine.
- No tool executes without a selected sandbox backend.
- If a policy cannot be enforced, fail closed with a precise reason.
- No auto mode without a sandbox.
- No unsandboxed retry without explicit user approval and an audit event.
- Protected paths are denied even inside the workspace: .git/hooks, .git/config, .ram executable config, shell startup files, SSH, cloud credentials, keychains.
- Network is deny by default on Windows 10; use the elevated strict tier only with explicit approval.
- Do not use MXC audit mode for untrusted code.
- Do not weaken a security test to make it pass.

## 9. Testing rules

Every checkpoint must include:

- unit tests for new logic,
- property or fuzz tests where the input is adversarial,
- an integration test for the user-visible behavior,
- a failure-path test,
- a regression test for any bug fixed,
- a benchmark or measurement if the checkpoint changes performance.

Definition of done:

1. Code compiles with warnings denied.
2. Tests pass on the current platform.
3. New public API has docs and an example.
4. Events and telemetry are defined.
5. Error paths are tested.
6. Performance impact is measured.
7. Security review is done for policy, sandbox, secrets, network or plugins.
8. PROGRESS.md is updated.
9. A commit exists with the checkpoint id.

## 10. Error handling rules

- No panics in library code. No unwrap or expect outside tests.
- Use typed errors with context and a stable code.
- A tool failure becomes a model-visible error with a remedy; it never crashes the loop.
- A provider error maps to a typed ProviderError with retryability.
- A sandbox denial maps to a SandboxViolation with operation and path.
- Log the cause once, at the boundary; do not duplicate stack traces.
- Never swallow an error silently. If a failure is expected, return a status.

## 11. Dependency rules

- No new dependency without a license, maintenance and security check.
- Prefer std, tokio, serde, thiserror, tracing, reqwest, rusqlite, blake3, zstd.
- Use rmcp for MCP, mxc-sdk for sandbox, clap for CLI, ratatui only for the later TUI.
- Do not add a dependency that duplicates an existing seam provider.
- Pin versions. Update deliberately.
- cargo-deny and cargo-vet must pass.
- No GPL or AGPL dependencies in the core.

## 12. Rust style rules

- Edition 2024, MSRV current stable minus two.
- rustfmt and clippy clean; warnings denied in CI.
- Prefer explicit types at public boundaries.
- No unsafe outside platform helpers and FFI; every unsafe block has a safety comment and a test.
- No blocking work on the async reactor; use the blocking pool.
- Bounded channels and queues; no unbounded growth.
- Deterministic serialization: sorted keys, ordered collections.
- Every public error type implements std::error::Error.
- Feature flags must not change the protocol schema.

## 13. Protocol and event rules

- Event envelope includes schema_version and event_uid.
- Every event has a stable kind and a tested upcaster.
- Unknown fields are ignored; unknown state-affecting events are not.
- Protocol changes are additive within a major version.
- Error codes are stable and documented.
- Every request has an idempotency key where retry is possible.
- Model-visible implies logged.
- No hidden prompt mutation.

## 14. Context and RAG rules

- The static prefix is byte-stable within a turn.
- New tools never edit segment 2; use deferral.
- Volatile data lives only in segment 7.
- Compaction preserves user messages and explicit constraints verbatim.
- Every retrieval result carries source, path, range, hash and score.
- Changing the embedding model creates a new index generation.
- RAG is local-first; API embedding is opt-in.
- No silent fallback from a failed embedding provider.

## 15. Orchestration rules

- Results return in call order; events remain causal.
- Conflicting tool calls serialize; unknown conflicts serialize.
- A cancelled parent cancels every child and process group.
- No orphan process or task after cancel or crash.
- Subagent policy is the intersection of parent and child; the tighter rule wins.
- No subagent above the parent's permission ceiling.
- 100+ agents only with budgets, fair scheduling and a soak test.

## 16. Documentation rules

- Every document has a version, date, status and owner.
- Every phase and checkpoint has an id.
- PROGRESS.md is updated at every checkpoint.
- Architecture decisions are recorded as ADRs.
- Do not document aspirational behavior as implemented.
- Keep commands runnable and paths current.
- Do not use emojis in engineering docs unless the owner asks.

## 17. AI behavior rules

The AI lead agent must:

- state the checkpoint it is working on,
- read before editing,
- make the smallest coherent change,
- run the relevant tests,
- report exact results,
- update PROGRESS.md,
- commit with the checkpoint id,
- ask when a decision changes scope or security.

The AI lead agent must not:

- claim a test passed without running it,
- invent benchmark numbers,
- silently change a public API or security default,
- start UI work before the engine,
- add telemetry or network calls without an event and opt-in,
- use force-push or destructive git commands,
- delete user work without confirmation,
- paste secrets into chat or files.

## 18. What to ask the owner

Ask before:

- changing the base fork or architecture,
- making the repo public,
- changing a security default,
- adding a paid service or a new provider account,
- cutting a P0 feature,
- changing the benchmark target,
- deleting a document or a branch.

Decide without asking:

- test structure,
- internal module names,
- error message wording,
- refactor within a checkpoint,
- documentation wording.

## 19. Trail rules

- Use Trail before broad grep when the code graph has nodes.
- Run trail build after large code changes.
- Commit .trail/, AGENTS.md and GEMINI.md; do not commit .trail/cache or local settings.
- Do not edit the trail block in AGENTS.md manually; add project rules outside it.
- If Trail returns 0 nodes, the repo has no indexed code yet; do not treat it as a failure.

## 20. Checkpoint report format

Every checkpoint report must include:

- checkpoint id and title,
- status: done, blocked or partial,
- files changed,
- tests run and results,
- measurements,
- risks or follow-ups,
- commit hash,
- next checkpoint.

Example:

~~~text
C0.2 — Restore Chat Completions wire path
Status: done
Files: ...
Tests: cargo test -p codex-core ... (42 passed)
Measurement: NIM tool-call latency 1.4 s p50
Commit: abc1234
Next: C0.3 NIM provider and tool call
~~~

## 21. Non-negotiable invariants

1. No secrets in git.
2. No tool without a sandbox.
3. No policy that cannot be enforced.
4. No untested checkpoint marked done.
5. No benchmark claim without a trace.
6. No UI before engine GA.
7. No silent downgrade.
8. No orphan processes.
9. No model-visible data outside the log.
10. No force-push main.
