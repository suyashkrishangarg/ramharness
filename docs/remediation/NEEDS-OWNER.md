# Open Decisions Requiring Owner Direction (R0)

**Date:** 31 October 2026  
**Auditor:** AI Lead Agent  
**Context:** In accordance with Remediation Ground Rule 4 ("Do not record owner decisions or approvals you cannot quote from the owner. Put needed decisions in docs/remediation/NEEDS-OWNER.md and keep working on other packages.")

---

## 1. Physical Windows 10 Host Verification (C3.2)
- **Context:** The `AppContainerBackend` and helper binary (`ram-appcontainer-helper`) are implemented and tested via unit tests on Windows 11. However, under Ground Rule 2, Windows 10 (Build 19045, 22H2) cannot be marked `done` or `verified` without running on actual Windows 10 hardware or an automated VM runner.
- **Needed Decision:** Does the owner have access to a physical Windows 10 machine or a Windows 10 VM image to run the validation suite, or should C3.2 remain classified as `implemented-unverified` until CI runners or VM infrastructure are provided?

## 2. Frontier Model Baseline Budget for R3
- **Context:** R3 requires re-baselining benchmarks and running Codex and Claude Code comparisons on the same tasks to compare tokens per solved task honestly against PRD targets.
- **Needed Decision:** Does the owner approve a budget for running the frontier models (OpenAI Codex / Anthropic Claude Code) on the 20-task and 50-task suites, or should development remain pinned to the free NVIDIA NIM tier?

## 3. PRD §7 vs GA Cut Ladder Reconciliation
- **Context:** `PRD.md` Section 7 lists MCP client/server, OAuth, resources, skills, and hooks as **P0** (required for engine GA). However, `Phases.md` Section 3.1 (GA Cut Ladder) explicitly designated MCP and skills/hooks as **Tier 1 (post-GA deferral)**.
- **Needed Decision:** Should `PRD.md` Section 7 be formally amended to reflect MCP and skills/hooks as P1 (matching the GA cut ladder), or is engine GA blocked until MCP and skills/hooks are fully implemented?

## 4. Independent Security Review (C8.5) Scope
- **Context:** Remediation package R4 mandates dropping the claim "zero escapes" until independent review (C8.5).
- **Needed Decision:** Direction on whether an external third-party security firm will be contracted for C8.5, or what independent audit protocol the owner intends to establish before GA sign-off.

