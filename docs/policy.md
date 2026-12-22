# Policy and approvals — C2.3

- **Status:** done
- **Date:** 28 October 2026
- **Checkpoint:** C2.3 — policy and approvals
- **Crate:** `engine/crates/ram-policy`
- **Engine:** `PolicyEngine::evaluate`
- **Approvals:** `ApprovalRegistry`
- **Tests:** `engine/crates/ram-policy/src/*.rs` (unit),
  `engine/crates/ram-policy/tests/policy.rs` (integration)
- **Decision record:** ADR 0010

## 1. What one decision means

`PolicyEngine::evaluate` returns a `PolicyDecision` with a `Decision` of
`Allow`, `Ask` or `Deny`, a reason, the rule that matched (if any) and an
optional rule suggestion.

The order is fixed:

1. **Protected paths.** Any path resource that `ProtectedPaths` marks is
   denied, even inside the workspace. `danger-full-access` lifts this and the
   trust check below (`PolicyConfig::with_unconfined`, ADR 0061).
2. **Project trust.** An executable call is denied while the project is
   `Unknown` or `Untrusted`. Reads and writes are still evaluated normally.
3. **Rules.** Deny beats ask beats allow. An allow rule only applies when it
   covers every resource in the call.
4. **Mode baseline.** The mode supplies the answer when no rule matched.

The result is fail-closed: every path that cannot be decided is an ask or a
deny, never an allow.

## 2. Permission modes

| Mode | Read | Write inside | Write outside | Exec |
| --- | --- | --- | --- | --- |
| `read-only` | allow | ask | ask | ask |
| `workspace-write` | allow | allow with a sandbox, else ask | ask | ask |
| `danger-full-access` | allow | allow | allow | allow |

`danger-full-access` is rejected unless `PolicyConfig::allow_full_access` is
set. A session runs it outside the sandbox; with
`RAMHARNESS_REQUIRE_SANDBOX=1` it stays inside. `workspace-write` without a sandbox asks for
writes. This is the "no auto mode without a sandbox" rule from `Rules.md`.

## 3. Rule schema

```json
[
  {
    "decision": "deny",
    "tool": "bash",
    "command_prefix": ["git", "push"],
    "source": "user",
    "reason": "pushing is the owner's call"
  },
  {
    "decision": "allow",
    "path": "src/**",
    "access": "write",
    "source": "project"
  }
]
```

| Field | Required | Meaning |
| --- | --- | --- |
| `decision` | yes | `allow`, `ask` or `deny` |
| `tool` | no | Tool name or `*` |
| `command_prefix` | no | First tokens of a shell command |
| `path` | no | Glob matched against relative and absolute paths |
| `access` | no | `read`, `write` or `execute` |
| `source` | no | `user` (default), `project`, `session`, `suggestion` |
| `reason` | no | Shown to the user instead of the default reason |

Rules are parsed with `RuleSet::from_json`, which rejects non-arrays, empty
fields and invalid globs. Unknown fields are rejected so a typo cannot silently
widen a rule.

### Matching details

- A rule matches when every field it declares matches.
- `path` matches the workspace-relative path first and the absolute path
  second. Case is ignored on Windows and exact on Unix.
- `access` applies to path resources only.
- `command_prefix` requires a non-compound command for `allow`. A `deny` or
  `ask` prefix rule also matches the first command of a compound script, so
  `git push && rm -rf target` cannot slip past a rule that denies `git push`.
- A compound script is one containing `&&`, `||`, `;`, `|`, a newline, a
  redirection, a backtick or `$(`.
- An allow rule for one path does not allow a call that touches another path.

## 4. Project trust

`ProjectTrust` is `Trusted`, `Untrusted` or `Unknown` (the default).
`TrustStore` records a decision and its reason in memory.

- Project rules are ignored until the project is `Trusted`.
- Executable calls are denied while the project is not `Trusted`.
- Reads and writes follow the mode and rules.

A cloned repository cannot widen its own permissions: its rules do not apply,
and its hooks and shell configuration cannot run until the owner trusts it.

## 5. Approvals

```text
register -> pending -> resolve (first client wins)
                    -> wait (blocks until resolve or timeout)
                    -> cancel
                    -> timeout (stored as TimedOut, fails closed)
```

| Case | Result |
| --- | --- |
| Approve | `Approved` with the original arguments, `edited = false` |
| Approve with different JSON | `Approved` with the edited arguments, `edited = true` |
| Deny | `Denied` with the client and optional reason |
| Timeout | `TimedOut`; a later `resolve` gets `AlreadyResolved` |
| Cancel | `Cancelled`; every waiter wakes |
| Second client | `AlreadyResolved` with the winner's outcome |
| Unknown id | `Unknown` |

Edited arguments are **not** executed directly. The caller prepares the call
again with the edited JSON, so path confinement, protected paths and argument
validation run again. `tests/policy.rs` covers the case where an approval is
edited to point at `.git/config`; the dispatcher refuses it.

`pending()` marks expired requests as `TimedOut` even when nobody is waiting,
so a client cannot list a stale prompt and approve it afterwards.

## 6. Rule suggestions

`PolicyEngine::suggest_allow_rule` returns the narrowest allow rule for an ask:

| Call | Suggestion |
| --- | --- |
| `cargo test --all` | `tool: "bash"`, `command_prefix: ["cargo", "test"]` |
| `ls -la` | `tool: "bash"`, `command_prefix: ["ls"]` |
| Edit `src/a.rs` | `tool: "edit"`, `path: "src/a.rs"`, `access: "write"` |
| Write to `generated/` | `tool: "edit"`, `path: "generated/**"`, `access: "write"` |
| `cargo test && curl example.com` | none (a prefix rule would be unsound) |
| Read-only call | none (the mode already allows it) |

Glob metacharacters in a real file name are escaped, so `a[1]*.txt` stays one
file.

## 7. Test evidence

| Criterion | Result | Tests |
| --- | --- | --- |
| allow/ask/deny tests pass | **Met.** Mode baselines, rule decisions and protected paths are covered by unit and integration tests | `read_only_allows_reads_and_asks_for_writes`, `workspace_write_allows_writes_inside_and_asks_outside`, `deny_beats_ask_beats_allow_on_a_real_plan` |
| edited args | **Met.** An approval replaces the arguments; the edited call is prepared again and runs; an edit aimed at `.git/config` is refused | `an_edited_approval_revalidates_and_runs_the_edited_arguments`, `an_edited_approval_cannot_reach_a_protected_path` |
| timeout | **Met.** A 40 ms approval returns `TimedOut`, a late approval is rejected and the file is unchanged | `an_approval_timeout_fails_closed_and_nothing_runs`, `a_timeout_fails_closed`, `resolving_after_the_deadline_is_rejected_even_without_a_waiter` |
| Deny beats ask beats allow | **Met.** The rule set returns deny over ask over allow, and the mode baseline cannot override a deny | `decision_order_is_deny_over_ask_over_allow`, `a_deny_rule_beats_an_allow_rule`, `an_ask_rule_beats_an_allow_rule`, `a_deny_rule_beats_an_ask_rule`, `a_deny_rule_beats_the_mode_baseline` |
| Two clients resolve one approval once | **Met.** Two threads race on one id: exactly one `Ok`, one `AlreadyResolved`, and both `wait` calls return the same outcome | `two_clients_resolve_one_approval_once` (unit and integration) |
| Protected paths | **Met.** A protected path is denied before the mode baseline and cannot be reached through edited approval arguments | `a_protected_path_is_denied_even_with_an_allow_rule`, `a_protected_path_is_denied_before_the_mode_baseline`, `an_edited_approval_cannot_reach_a_protected_path` |
| Project trust | **Met.** Untrusted projects deny exec, ignore project rules and still allow reads | `an_untrusted_project_denies_exec_but_allows_reads`, `an_untrusted_project_cannot_allow_itself_with_a_project_rule`, `project_rules_are_ignored_until_the_project_is_trusted` |
| Rule suggestions | **Met.** Command prefixes, exact paths, directory globs, escaping and the compound-command refusal | `suggest::tests::*` |

## 8. Limits

- **Trust and approvals are in memory.** A restart drops pending approvals and
  trust decisions; the daemon must treat a missing approval as denied.
  Persistence is a later checkpoint.
- **Command-prefix rules are approximate.** The sandbox remains the
  enforcement layer; a rule narrows prompts, it does not confine a process.
- **A protected path inside a shell command is invisible to the policy
  engine.** The sandbox policy denies it at runtime.
- **The server does not expose approvals yet.** C2.3 provides the engine and
  registry; C2.7 wires transports, token auth and the SDK.
- **The actor does not drive the engine yet.** The multi-step tool loop that
  calls `prepare`, `evaluate`, `execute` and records `tool.started` lands with
  the server/tool-loop checkpoint.
- **No rule hot-reload.** A `PolicyEngine` is immutable after construction;
  changing a rule means building a new engine.

## 9. Reproduction

```powershell
cd engine
$env:RUST_MIN_STACK = '33554432'
& "$env:USERPROFILE\.cargo\bin\cargo.exe" test -p ram-policy --offline
& "$env:USERPROFILE\.cargo\bin\cargo.exe" clippy -p ram-policy -p ram-tools --all-targets --offline -- -D warnings
& "$env:USERPROFILE\.cargo\bin\cargo.exe" fmt --all -- --check
```
