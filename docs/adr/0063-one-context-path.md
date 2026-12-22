# ADR 0063: One place that builds the context, and general prompts

Status: Accepted, 23 December 2026. Replaces the code of ADR 0012.

## Context

`ram-context` held a second way to build a prompt and to shorten a conversation: segments, a token
ledger, a constraint ledger, compaction and a base prompt with extra text for NVIDIA models. It was
written before the agent loop, had only tests as users, and was easy to take for what the model
reads.

## Decision

- That code and its tests are gone. `ram-context` reads the project's instruction files, and nothing
  else.
- The prompt a model reads comes from one place, `ram-agent/src/profile.rs`, and the tools' own
  descriptions.
- **Those texts are general.** They name no model, vendor, benchmark, project or known task, and no
  provider gets extra text. A fact about the computer (which shell it has) is fine. What one model
  needs belongs in a variant file the user chooses (ADR 0024), not in the harness.
- A change to a prompt is measured on more than one model.

## Consequences

About 2,900 lines fewer. Phase reports that name this code describe their own date.
