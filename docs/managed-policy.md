# Managed Policy v1 (C3.7)

- **Version:** 1.0
- **Date:** 20 December 2026
- **Status:** Implemented (`ram-policy`, `ram-events`)
- **Owner:** Suyash

Managed policy lets an organization enforce permission ceilings, disabled features, and baseline rules from a signed local file without a hosted control plane.

## Schema (`ramharness.managed-policy.v1`)

```json
{
  "payload": {
    "schema": "ramharness.managed-policy.v1",
    "key_id": "org-2026-01",
    "organization": "Example Corp",
    "issued_at_ms": 1760000000000,
    "expires_at_ms": 1791536000000,
    "lock_mode": "workspace-write",
    "disabled_features": ["mcp", "network", "danger_full_access"],
    "rules": [
      {
        "decision": "deny",
        "tool": "bash",
        "command_prefix": ["curl"],
        "source": "managed",
        "reason": "egress commands are blocked by org policy"
      }
    ]
  },
  "signature": "<base64 Ed25519 signature>"
}
```

## Verification & Fail-Closed Guarantees

`VerifiedManagedPolicy::load_file` / `verify` checks, in order:

1. **Ownership & path** (`OwnershipPolicy::RequireSystemOwned`): rejects relative paths and symlinks; on Unix, requires `uid == 0` and mode not group/world-writable (`mode & 0o022 == 0`). On Windows, full DACL verification is a follow-up.
2. **Schema**: must equal `ramharness.managed-policy.v1`.
3. **Validity window**: requires `issued_at_ms < expires_at_ms`.
4. **Signature presence**: missing or blank signatures fail with `ManagedPolicyError::Unsigned`.
5. **Key lookup**: `key_id` must exist in `ManagedPolicyTrustStore`; unknown keys fail closed.
6. **Ed25519 verification**: verifies the 64-byte signature over `b"ramharness-managed-policy-v1\n"` followed by canonical JSON (lowercased sorted `disabled_features`, all rules normalized to `RuleSource::Managed`).
7. **Time bounds**: rejects `now_ms < issued_at_ms` (`NotYetValid`) and `now_ms >= expires_at_ms` (`Expired`).

## Precedence & Enforcement

- **`lock_mode`**: `PolicyEngine::new` refuses any mode strictly more permissive than `lock_mode` (`ReadOnly < WorkspaceWrite < DangerFullAccess`), returning `PolicyError::ManagedLockViolation`.
- **`disabled_features`**: denies matching tool classes (`mcp`, `hooks`, `plugins`, `forge`, `browser`, `exec`), `network` (`web_fetch`, `web_search`), `computer_use` (`computer`), and `danger_full_access` before any user/project/session allow rule.
- **`RuleSource::Managed`**: rules are always evaluated even on untrusted projects and are preserved across `PolicyEngine::with_added_rules`.

## Runtime Loading (`ram-cli` / `ram-server`)

Set the following environment variables before starting `ramharness run`, `chat`, or `serve`:

- `RAMHARNESS_MANAGED_POLICY`: absolute path to the signed JSON policy file.
- `RAMHARNESS_MANAGED_POLICY_KEY`: base64-encoded Ed25519 verifying key (required whenever `RAMHARNESS_MANAGED_POLICY` is set; fails closed if missing).
- `RAMHARNESS_MANAGED_POLICY_KEY_ID`: key ID in the trust store (defaults to `"default"`).

`Server` passes the verified policy through `AgentOptions::managed_policy` (inherited by subagents), enforces it even if `--permission-mode` is omitted, emits `policy.loaded` durably on session open, and surfaces active policy metadata in `ramharness doctor`.

## Audit & Replay

`VerifiedManagedPolicy::to_event_payload()` emits the canonical `policy.loaded` event (`ram_events::kinds::POLICY_LOADED`) containing `policy_hash` (BLAKE3 hex digest of the domain-separated canonical bytes), `key_id`, validity window, `lock_mode`, `disabled_features`, and `rule_count`. `replay_active_policy_hash(&events)` reconstructs the active policy hash during session replay.

## Tests

```powershell
cd engine
.\..\scripts\cargo.ps1 test --package ram-policy --test managed_policy --locked
```
