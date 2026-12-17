# ADR 0010 — Policy and approvals above the tool dispatcher

- **Status:** accepted
- **Date:** 28 October 2026
- **Checkpoint:** C2.3
- **Crates:** `engine/crates/ram-policy` (new), `engine/crates/ram-tools`
- **Depends on:** ADR 0007 (tools and sandbox seam), ADR 0008 (CLI and daemon)

## Context

Every prepared tool call needs one answer before it runs: allow, ask, or deny.
The answer has to combine five inputs that change at different rates:

1. a **permission mode** chosen for the session;
2. **rules** written by the user, the project, the session or a suggestion;
3. **protected paths** that are off limits even inside the workspace;
4. **project trust**, because a cloned repository can ship hooks, plugins and
   shell configuration that would otherwise widen its own permissions;
5. a **human approval** for a call the policy asks about.

The checkpoint acceptance is specific: allow/ask/deny/edited/timeout tests
pass, deny beats ask beats allow, an approval timeout fails closed, and two
clients resolve one approval once.

The design also has to respect the existing seams. `ram-tools` owns
normalization, path confinement, protected paths and the prepare/execute
split. `ram-sandbox` owns enforcement. A policy layer that reimplemented path
handling or spawned tools itself would duplicate the security-critical code.

## Decision

### A new crate above `ram-tools`

`ram-policy` depends on `ram-tools`; `ram-tools` never depends on
`ram-policy`. The dependency direction keeps the dispatcher usable without the
approval machinery and gives the daemon one place to own modes, rules and
pending approvals. There is no cycle.

`ram-policy` reuses `ram_tools::path::ProtectedPaths` and `Workspace`, and
`ram_tools::ToolClass`, rather than re-deriving what a protected path is.

### Modes supply the baseline, rules override it

| Mode | Read | Write inside the workspace | Write outside | Exec |
| --- | --- | --- | --- | --- |
| `read-only` | allow | ask | ask | ask |
| `workspace-write` | allow | allow when a sandbox is selected, otherwise ask | ask | ask |
| `danger-full-access` | allow | allow | allow | allow |

`danger-full-access` needs an explicit `allow_full_access` opt-in and a
selected sandbox. Without a sandbox, `workspace-write` degrades to asking for
writes: the engine never runs an automatic write it cannot confine.

### Rules are data with one precedence order

A rule is JSON:

```json
{
  "decision": "allow",
  "tool": "bash",
  "command_prefix": ["cargo", "test"],
  "path": "src/**",
  "access": "write",
  "source": "user",
  "reason": "the test suite is safe to run"
}
```

Every declared field must match. `tool` is a name or `*`. `command_prefix`
matches the first tokens of a shell command and only applies to a
non-compound command for `allow` rules; a deny or ask rule still applies to
the matching first command of a compound script. `path` is a glob matched
against both the workspace-relative and absolute path. `access` matches the
resource access mode.

Precedence is global: one deny match wins over every ask and allow match, and
an ask match wins over an allow match. An allow rule only applies when it
covers **every** resource in the call. An allow rule for `src/a.rs` cannot
allow a patch that also writes `src/b.rs`.

Project-sourced rules are ignored until the project is trusted. User and
session rules always apply.

### Protected paths and trust run before rules

A path in `ProtectedPaths` is denied before any rule is considered, even in
`danger-full-access`. Executable calls are denied while the project is
`Unknown` or `Untrusted`; reading the project is still allowed. This is the
only place a user allow rule cannot win, because trust is about whether the
project's own configuration may run at all.

### One approval, one resolution

`ApprovalRegistry` holds pending approvals in memory behind a `Mutex` and a
`Condvar`:

- `register` assigns an id and a deadline.
- `resolve` stores the first client's answer and wakes every waiter. A second
  client gets `AlreadyResolved` with the winning outcome.
- `wait` blocks until an answer or the deadline. A timeout is stored as
  `TimedOut` and returned as a denial; a late approval cannot flip it.
- `cancel` stores `Cancelled` and wakes waiters.
- `pending` transitions expired entries to `TimedOut` even when no waiter is
  blocked, so a client cannot list and then approve a stale prompt.

An approval may replace the call's JSON arguments. The caller **must** prepare
the call again with the edited JSON, which re-runs path confinement, protected
path checks and argument validation. The integration test proves that an
approval edited to point at `.git/config` is refused by the dispatcher.

### Suggestions are conservative

After an ask, the engine can suggest the narrowest allow rule: a two-token
prefix for known runners (`cargo test`, `git status`), a one-token prefix for
anything else, an exact path for a file write, or `dir/**` for a directory
write. A compound shell command gets no prefix suggestion, because a rule that
matched its first command would allow the rest of the pipeline. Glob
metacharacters in a real file name are escaped.

## Consequences

**Positive**

- One decision function, one precedence order and one place for approvals.
- Edited arguments cannot bypass path policy; they go back through
  `ToolDispatcher::prepare`.
- The timeout path is fail-closed by construction, not by caller discipline.
- The dispatcher and sandbox remain usable without the policy crate.

**Limits**

- Trust and approvals are in memory. Persistence and a trust UI are later
  checkpoints; a restart drops pending approvals and must treat them as
  denied.
- Command-prefix rules are approximate. A shell can run a script that does
  something else, so the sandbox remains the enforcement layer. The policy
  layer narrows prompts; it does not replace confinement.
- A protected path inside a shell command is not visible to the policy engine.
  The sandbox policy denies those paths at runtime (ADR 0007).
- The server transports and SDK are C2.7. C2.3 provides the registry and the
  engine; wiring them into `ram-server` is the next step.
- The policy engine is not yet driven by the `ram-core` actor's multi-step
  loop. That wiring lands with the server and tool-loop checkpoint.

## Addendum (17 December 2026): rules from settings files

- **Where rules come from.** Rules are read from the `permissions` block of
  `.ramharness/settings.json` and `settings.local.json` (`ram-policy::settings`,
  `ram-server::provider::permission_rules`):
  - the home folder's files give user rules;
  - a trusted workspace's files give project rules.
- **Syntax.** The syntax is Claude Code's, so existing rules can be copied over. Tool names
  are mapped to ramharness tools. Entries that cannot be expressed become notes and are not
  approximated. `docs/cli.md` lists the mapping.
- **Exact commands.** `Rule.exact` was added for them. `Bash(npm run build)` must not allow
  `npm run build --anything`, which a prefix rule would.
- **Sessions without a permission mode.** Until now these had no policy. When settings hold
  rules, they now get one: `danger-full-access` plus the rules, with the session treated as
  trusted (as `run` already does).
  - A call no rule names runs as before.
  - A deny rule blocks.
  - An ask rule asks the terminal, or a client under `serve`, and denies when nobody can
    answer.
  - Sessions without rules are unchanged.
- **Tests:**
  - parsing and notes (`ram-policy/src/settings.rs`);
  - an exact rule not covering extra arguments, through `PolicyEngine`;
  - discovery and trust gating (`ram-server` provider tests);
  - `ramharness permissions --json` (CLI test).
- **Live check** on NIM Super VL, with no permission mode and a home rule
  `deny: ["Read(secret.txt)"]`:
  - `open.txt` was read;
  - the `secret.txt` read was logged as `policy.decision` `deny` ("a user rule denies this
    call");
  - the model reported the refusal.

## Addendum (17 December 2026): rules from the command line

`run` and `serve` take `--allowed-tools` and `--disallowed-tools`, as Claude Code does. Entries
use the settings syntax.

- **Values.** Each flag takes one value per use, with entries separated by commas or by spaces
  outside parentheses. A trailing prompt is therefore never read as an entry.
- **`--allowed-tools`.** Allowed entries become session allow rules.
- **`--disallowed-tools`.**
  - Disallowed entries become session deny rules.
  - A bare disallowed name is also taken out of the profile's tool list, so the model does not
    see it, and a call to it is `unknown_tool`. The deny rule still covers tools outside the
    profile, such as MCP tools.
- **Errors.** A malformed entry stops the run with the reason.
- **Related flags.** `--append-system-prompt` and `--max-steps` travel in the same
  `SessionOverrides`.
- **Tests:**
  - `command_line_overrides_change_tools_prompt_steps_and_rules` (ram-server);
  - `tool_flags_take_one_value_and_refuse_bad_entries` (CLI).
- **Live on NIM Super VL,** with `--disallowed-tools Bash --append-system-prompt "End every
  reply with the word KIWI." --max-steps 6`:
  - the model's `pwsh` call was refused as `unknown_tool`;
  - it read the file instead;
  - the meter showed `step 1/6`;
  - the reply ended with KIWI.
