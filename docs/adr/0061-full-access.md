# ADR 0061: full access has no sandbox

- Status: accepted, 2026-12-22 (the owner's decision). Changes ADR 0010 for this mode.

## Context

`danger-full-access` stopped the questions but kept the sandbox: the agent could not write or
read outside the workspace, had no internet unless the network switch was on, and could not
touch `.env` or `.git/config`. People who chose "Full access" got refusals and took the mode for
broken. Claude Code's `bypassPermissions` and Codex's `danger-full-access` have no such limits.

## Decision

- In `danger-full-access` commands run as the user, outside the sandbox, with the user's own
  environment and the network. The file tools take any path, and no path is protected. The
  project need not be trusted, and no sandbox is needed, so the mode works on Windows 10.
- What still holds: the user's own `deny` and `ask` rules, a managed policy (which can also
  forbid the mode), and plan mode, which stays in the sandbox until the plan is approved.
- `RAMHARNESS_REQUIRE_SANDBOX=1` keeps every mode inside the sandbox.
- The keys of model providers are left out of the commands' environment. The desktop app hands
  them to the engine from the credential store; a command that prints its environment would put
  them in the conversation.
- A settings file still cannot turn the mode on (ADR 0050); a person chooses it.
- The model is told, by the logged mode note, that there is no sandbox.
- A change of permission mode counts from the agent's next step, not from the next prompt.
- "Sandbox only" (no mode) is unchanged: it never asks, and the sandbox is the limit. Scripts and
  benchmarks that used full access to avoid questions should use it instead.

## Consequences

In this mode a wrong command can damage anything the user can. Checkpoints cover the workspace
only. The app and the command line say so where the mode is chosen.
