# Policy Map & Full-Tool Sandbox — C3.4

- **Status:** verified
- **Date:** 31 October 2026
- **Checkpoint:** C3.4 — Full-tool sandbox
- **Crates:** `engine/crates/ram-policy`, `engine/crates/ram-tools`

This document defines the complete policy map, tool class taxonomy, capability token
architecture, and decision event logging for the ramharness.

---

## 1. Security Invariants

In accordance with Phase 3 security principles:
1. **No Tool Skips Policy:** Every tool call—whether file access, shell execution, MCP,
   plugin, hook, forge, or browser automation—must be evaluated by [`ram_policy::PolicyEngine`].
2. **Cryptographic Capability Tokens:** When a tool call is permitted, the policy engine
   mints a cryptographically signed [`ram_policy::CapabilityToken`] (BLAKE3 keyed hash) bound
   to the `call_id`, `tool`, `class`, `resources`, and an expiration timestamp (TTL).
   The execution dispatcher verifies this token before dispatching to any subsystem.
3. **Universal Sandbox Confinement:** No tool class bypasses directory confinement or protected
   roots. Out-of-root writes and protected path reads/writes are denied across all tool classes.
4. **Complete Decision Reconstructibility:** Every decision emits a `policy.decision` event
   record into the [`ram_policy::DecisionLog`], allowing complete post-hoc auditability.

---

## 2. Tool Class Taxonomy & Baseline Matrix

The engine categorizes all operations into 8 distinct `ToolClass` variants:

| Tool Class | Typical Tools | Default Mode Behavior (`WorkspaceWrite`) | Read-Only Mode | Untrusted Project Baseline |
| --- | --- | --- | --- | --- |
| **`ReadOnly`** | `read`, `glob`, `grep`, `list_dir` | **Allow** (inside workspace & unconfined roots) | **Allow** | **Allow** (reads allowed) |
| **`Write`** | `edit`, `apply_patch` | **Allow** (inside workspace with sandbox active) | **Ask** | **Ask** / **Deny** outside ws |
| **`Exec`** | `bash`, `pwsh`, `cmd` | **Ask** (or rule-governed allow) | **Ask** | **Deny** (exec blocked until trust) |
| **`Mcp`** | `mcp:*` tool calls | **Ask** (or rule-governed allow) | **Ask** | **Deny** (extensions blocked) |
| **`Hook`** | `hook:*` lifecycle hooks | **Ask** (or rule-governed allow) | **Ask** | **Deny** (hooks blocked) |
| **`Plugin`** | `plugin:*` extensions | **Ask** (or rule-governed allow) | **Ask** | **Deny** (plugins blocked) |
| **`Forge`** | `forge:*` code generator | **Allow** (inside workspace with sandbox active) | **Ask** | **Ask** / **Deny** outside ws |
| **`Browser`** | `browser:*` automation | **Ask** (or rule-governed allow) | **Ask** | **Deny** (external egress blocked) |

---

## 3. Capability Token Flow

```mermaid
sequenceDiagram
    participant Model as Model / Client
    participant Dispatcher as ToolDispatcher
    participant Policy as PolicyEngine
    participant Sandbox as SandboxBackend

    Model->>Dispatcher: ToolCall (id, name, args)
    Dispatcher->>Dispatcher: prepare (normalize, check protected paths)
    Dispatcher->>Policy: PolicyRequest (call_id, tool, class, resources)
    Policy->>Policy: Evaluate (bypass check, trust gate, rules, baseline)
    alt Allowed
        Policy->>Policy: Mint CapabilityToken (BLAKE3 signed)
        Policy->>Policy: Record to DecisionLog
        Policy-->>Dispatcher: PolicyDecision::Allow + CapabilityToken
        Dispatcher->>Dispatcher: Verify CapabilityToken matches call & resources
        Dispatcher->>Sandbox: Execute inside Container
        Sandbox-->>Dispatcher: Outcome
        Dispatcher-->>Model: ToolResult
    else Denied / Requires Approval
        Policy->>Policy: Record to DecisionLog
        Policy-->>Dispatcher: PolicyDecision::Deny / Ask
        Dispatcher-->>Model: ToolFailure (Model-visible remedy)
    end
```

---

## 4. Protected Paths Enforcement across Classes

The following paths are permanently protected by `ProtectedPaths` and denied across all 8 tool classes:
- Git metadata & hooks: `.git/config`, `.git/hooks/*`
- Shell startup scripts: `.bashrc`, `.bash_profile`, `.profile`, `.zshrc`, `Microsoft.PowerShell_profile.ps1`, `profile.ps1`, `Microsoft.VSCode_profile.ps1`, `autoexec.bat`, `autorun.cmd`, `autorun.bat`
- Secrets & credentials: `.env*` (except `.env.example`), `.ssh/*`, `.aws/*`, `.gnupg/*`, `~/.ramharness/secrets/*`
- System persistence: Registry `HKCU\...\CurrentVersion\Run`, Startup folders

---

## 5. Verification Evidence

The integration suite in `engine/crates/ram-policy/tests/full_tool_sandbox.rs` tests:
- **Allow & Deny for all 8 tool classes:** 10/10 test cases passed.
- **MCP bypass containment:** Denied.
- **Hook & Plugin unauthorized persistence:** Denied.
- **Capability token tampering:** Rejected with `InvalidSignature`.
- **Capability token expiry:** Rejected with `Expired`.
- **Decision log event generation:** Emits valid `policy.decision` event envelopes with complete decision metadata.
