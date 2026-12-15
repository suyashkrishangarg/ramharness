# Proposed Rules.md Amendments (R0)

**Date:** 31 October 2026  
**Auditor:** AI Lead Agent  
**Context:** In accordance with Remediation Ground Rule 6 ("Do not edit Rules.md. Write proposed changes as a diff in docs/remediation/rules-proposals.md.")

---

## Proposal 1: Incorporate Ground Rules into Verification Protocols

```diff
--- a/Rules.md
+++ b/Rules.md
@@ -105,6 +105,15 @@
+## 12. Verification and Claims Standard
+
+1. No test, build, or CI run shall be claimed as passed unless executed in the active session with the exact command and result quoted in committed evidence.
+2. Any capability, platform (e.g. Windows 10, macOS, Linux, ARM64), or security property not verifiable on the physical development host shall be designated "implemented, unverified", never "done" or "verified".
+3. Tests and acceptance criteria must never be weakened, skipped, deleted, or rewritten to make them pass. Failing tests are findings to be recorded.
+4. Owner decisions or approvals must never be recorded unless directly quoted from an explicit owner communication.
+5. Cryptographic and security claims must be scoped strictly to their verified threat model (e.g., in-process keyed hash vs. cross-boundary asymmetric signature).
+6. Session purging claims must accurately reflect persistent database unallocated pages (WAL) and blob reference counting.
```

---

## Proposal 2: Explicit Single-Engine-Path Architectural Rule

```diff
--- a/Rules.md
+++ b/Rules.md
@@ -52,6 +52,11 @@
+## 4.1 Single Engine Execution Path
+
+1. All user-facing commands (`ramharness run`, `ramharness serve`) and benchmark harnesses must drive execution exclusively through the `ram-core` session actor.
+2. Legacy fork execution paths (e.g. `ramharness exec --legacy`) are retained for historical evaluation only and must never serve as the engine under test for phase exit gates or benchmark comparisons.
+3. Every tool execution must structurally pass through the unified pipeline: parse -> validate -> classify -> policy/approval -> scheduler -> checkpoint -> durable tool.started -> sandbox exec -> reduce -> log -> return.
```

