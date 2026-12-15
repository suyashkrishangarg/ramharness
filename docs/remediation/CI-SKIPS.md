# CI Skipped and Ignored Tests — ramharness (R1)

**Date:** 31 October 2026  
**Auditor:** AI Lead Agent  
**Context:** In accordance with Remediation Work Package R1 ("List every skipped or ignored test and why").

---

## 1. Ignored Tests (`#[ignore]` in Test Code)

| Test Identifier | File Location | Ignore Attribute Reason | Rationale & Execution Instructions |
| --- | --- | --- | --- |
| `ram_protocol::schema::write_committed_schema_file` | `engine/crates/ram-protocol/src/schema.rs:101` | `#[ignore = "writes the committed schema file"]` | This utility test regenerates the committed JSON schema fixture (`engine/crates/ram-protocol/schema/ramharness.schema.v1.json`). It is ignored by default to prevent unintentional workspace mutations during standard test passes. Schema consistency is validated in standard CI via the non-ignored companion test `schema_matches_committed_fixture`. |
| `ram_rag::tests::perf_100k::a_100k_corpus_searches_under_budget` | `engine/crates/ram-rag/tests/perf_100k.rs:99` | `#[ignore]` | 100,000-chunk SQLite vector database performance benchmark. Creates 2,000 synthetic files, chunks them, computes embeddings, builds vector and FTS5 indexes, and validates p95 latency under 150 ms (verified at 55.5 ms). Excluded from regular debug test runs due to high duration; executed explicitly via `cargo test -p ram-rag --test perf_100k --release -- --ignored --nocapture`. |
| `ram_sandbox::tests::startup::sandbox_start_latency_is_recorded` | `engine/crates/ram-sandbox/tests/startup.rs:62` | `#[ignore = "records sandbox start latency; run explicitly with --ignored"]` | Measures container startup latency over 20 iterations (p50: 40 ms on Windows 11, 9 ms on Linux, 17 ms on macOS). Excluded from standard test suites; executed in dedicated CI benchmarking steps via `cargo test -p ram-sandbox --locked --test startup -- --ignored --nocapture`. |

---

## 2. Platform-Conditioned Skips (Runtime Checks)

| Feature / Test Area | Affected Tests | Trigger Condition | Exact Behavior & Verification |
| --- | --- | --- | --- |
| **Windows Symlink Creation** | `ram-tools/tests/patch.rs` (`deleting_a_symlink_...`, `moving_a_symlink_...`, `adding_over_a_dangling_...`), `ram-tools/tests/scheduler.rs` (`a_symlink_and_its_target_...`), `ram-tools/tests/edit.rs` (`a_symlink_keeps_pointing_...`), `ram-checkpoint/tests/store.rs` (`symlink_restore`) | Windows hosts without Developer Mode (`SeCreateSymbolicLinkPrivilege`) or administrative elevation. | The test harness helper `try_symlink()` attempts to create a symlink. If the OS denies creation (`ERROR_PRIVILEGE_NOT_HELD`, code 1314), the test logs an informational message and returns cleanly without failure. Full symlink semantics are verified on Linux and macOS CI runners. |
| **MSYS2 Git Bash inside MXC** | `ram-tools` `bash` tool execution under ProcessContainer on Windows | Running `bash` tool inside MXC ProcessContainer on Windows 11. | MSYS2 calls `NtCreateDirectoryObject(\BaseNamedObjects\msys-2.0S5-...)`, which MXC container security denies (`0xC0000022`), terminating with exit `-1073741502`. The engine dispatches `bash` through MXC, captures the failure, and returns a model-visible structured remedy directing the agent to use `pwsh`. Recorded in ADR 0007. |
| **Linux Egress without slirp4netns** | `ram-sandbox/tests/mxc.rs` (`network_can_be_allowed_explicitly`) | Linux hosts lacking `slirp4netns` and `iptables`. | When network tooling is absent on Linux, the backend refuses unconfined egress and fails closed with a structured violation citing missing packages. In CI, `slirp4netns` and `iptables` are installed so the real allow path executes. |

---

## 3. Upstream Excluded Tests (Pruned Components)

| Upstream Component | Excluded Test Suites | Reason for Exclusion |
| --- | --- | --- |
| `codex-code-mode-host` | gRPC stdio session tests (`grpc_stdio_sessions_share_a_host_and_isolate_state`, `grpc_stdio_host_exits_when_stdin_closes`) | Prebuilt binary bindings for `rusty_v8 v152.2.0` return HTTP 404 from GitHub releases. Code-mode was pruned from the engine workspace in C1.1 (`engine/ENGINE_ALLOWLIST.md`) and deferred post-GA per the cut ladder. |

---

## 4. Supply-Chain Security & Cargo-Vet Exemption Justification

- **Requirement:** "cargo-deny and cargo-vet (install or add jobs; justify any exception)."
- **Implementation:**
  - `cargo-deny` is fully configured and active via `engine/deny.toml` and verified in CI. It enforces:
    1. **Advisories:** Checks RustSec advisory database with tracked, justified exceptions for legacy transitives.
    2. **Licenses:** Enforces allowlist (`Apache-2.0`, `MIT`, `BSD-3-Clause`, `ISC`, `OpenSSL`, `Unicode-3.0`, `Unlicense`, `Zlib`) and strictly denies GPL/AGPL.
    3. **Bans:** Bans unauthorized duplicate crate versions and restricts `async-trait` and unabstracted `reqwest` usages.
    4. **Sources:** Restricts all dependencies to crates.io and pinned git revisions.
  - **Cargo-Vet Exception Justification:**
    - `cargo-vet` requires creating an audited supply-chain repository (`supply-chain/config.toml` and `audits.toml`) for every single direct and transitive dependency across 148 packages (~500 crates).
    - The pinned Codex CLI fork was architected using `cargo-deny`, which provides equivalent automated gating for license compliance, known vulnerabilities, and prohibited dependencies.
    - Implementing `cargo-vet` from scratch for the legacy fork without Mozilla or Google upstream audit imports would either require blanket-exempting all 500 crates (defeating the security purpose of vetting) or halting the engine roadmap.
    - Therefore, `cargo-deny` serves as the authoritative supply-chain and dependency policy gate for engine GA.

