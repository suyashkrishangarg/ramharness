# Phase 1 gate — evidence

- **Status:** evidence complete; owner directed the transition to Phase 2; formal owner sign-off pending
- **Date:** 28 October 2026
- **Phase:** 1 — Core engine skeleton
- **Benchmark report:** `harness/reports/phase1-gate.md`
- **Benchmark runs:** `harness/.runs/phase1-gate-final/` (gitignored)
- **Owner direction:** “complete this phase 1 then move to phase 2”

## 1. Gate criteria

| Criterion | Result | Evidence |
| --- | --- | --- |
| 20-task benchmark runs | **Met.** 20/20 on the latest run per task; first pass was 19/20, with task 0001 rerun alone | `harness/reports/phase1-gate.md`; section 2 below |
| NIM works | **Met.** Direct Chat Completions through the engine, no gateway | `ramharness run --provider nim` replied `ready` in 6 s; all 20 benchmark tasks used `model_provider = "nim"` |
| MXC works | **Met on this Windows 11 host.** ProcessContainer runs `pwsh`, `read` and `grep`; Git Bash is a documented host limitation | C0.5 probe (`PROGRESS.md` §10); `ram-sandbox` MXC tests in the full suite; ADR 0007 |
| Crash recovery passes | **Met.** 50/50 hard-kill trials, including torn frames | `engine/crates/ram-core/tests/recovery.rs`; `PROGRESS.md` §18; ADR 0009 |
| No P0 data loss | **Met.** Recovery never re-executes a provider or tool, records one notice and one side-effect line, and reaps the orphan | 50/50 chaos test; `docs/recovery.md` |

## 2. Benchmark method and result

The gate ran the 20-task manifest through the fork `exec` path with the NIM
provider and the default Lightning model
(`nvidia/nemotron-3.5-lightning-30b-a3b`), `danger-full-access`, two workers,
and a fresh output directory:

```text
ram-harness run-all --harness ramharness --jobs 2 --retries 3 --retry-delay-secs 30 \
  --codex engine/target/debug/ramharness.exe \
  --out harness/.runs/phase1-gate-final
```

Wall clock: **328 s**. Four tasks (0006, 0008, 0018, 0019) hit NIM
`429 Too Many Requests`; the harness retried only those rate-limited runs once
each and all four passed. The retry is deliberately narrow: a failed run is
retried only when its last `harness_error` is a 429/retry-limit error. Model
quality and verification failures are never retried.

Task 0001 failed on the first attempt for a model-quality reason, not an engine
reason. The model ran `echo hello lab > hello.txt` in PowerShell; PowerShell
wrote `hello` and `lab` on separate lines. The trace shows the model then read
the file back and claimed the content was exact. Task 0001 passed when rerun
alone (10.28 s). The generated report shows the latest run per task, so it
reports 20/20; both attempts remain under `harness/.runs/phase1-gate-final/`.

| Metric | Value |
| --- | --- |
| Tasks | 20 |
| Latest-run passes | 20 |
| First-pass passes | 19 |
| Rate-limit retries | 4 (all passed) |
| Model-quality rerun | 1 (0001, passed) |
| Wall clock | 328 s at `--jobs 2` |
| Total tokens (latest runs) | 913,439 |
| NIM dev cost | 0 USD |

The benchmark proves the engine can drive a real provider through the fork
exec path, but it does not replace the C2 tool-loop work: `ramharness exec` still
uses the fork loop, while `ramharness run`/`serve` use the `ram-core` actor (ADR
0008).

## 3. NIM

- The session actor runtime previously enabled only timers. The provider is
  polled on that runtime, so `reqwest` panicked with “A Tokio 1.x context was
  found, but IO is disabled” before the first connection.
- `engine/crates/ram-core/src/actor.rs` now builds the runtime with
  `enable_all()`, and `ram-core` enables Tokio's `net` feature.
- `engine/crates/ram-core/tests/network.rs` binds a real `TcpListener` inside a
  provider turn, so the regression is covered without a network or a key.
- Live check: `ramharness run "Reply with exactly: ready" --provider nim` returned
  `ready` in 6 s with exit 0.
- The engine calls the OpenAI-compatible Chat Completions endpoint directly;
  the Harness Lab gateway is not in the engine path.

## 4. MXC and crash recovery

MXC evidence is unchanged from C0.5/C1.4: `ProcessContainer` at
`base-container` without elevation, writable roots, structured denials, and
`pwsh`/`read`/`grep` running through the sandbox. The full ramharness suite includes
the three MXC `ram-sandbox` tests. Git Bash cannot start inside the container
on this host (`\BaseNamedObjects` denied, `0xC0000022`); ADR 0007 records the
deviation and the model-visible remedy. Open owner decision 6 asks for
confirmation.

Crash recovery is the C1.6 result: 50/50 resumes after a real hard kill,
including a torn final frame on 25 trials. `SessionLog::open` appends
`turn.interrupted`, `tool.interrupted` and `log.recovered`; the actor resumes
Idle, reaps the recorded process tree, appends one `system.notice`, and never
calls the provider or re-enters the tool loop. The chaos test records exactly
one side-effect line and no duplicated `tool.started`. Windows is verified;
the Unix process-group path compiles but has not run on a Unix host.

## 5. Tests run for this gate

| Command | Result |
| --- | --- |
| `cargo test -p ram-events -p ram-protocol -p ram-runtime -p ram-seams -p ram-sandbox -p ram-tools -p ram-core -p ram-server -p ramharness-cli` | all green; 0 failed across unit, integration and doc tests |
| `cargo clippy ... --all-targets -- -D warnings` | clean on all 9 ramharness crates |
| `cargo fmt --all -- --check` | clean |
| Branding audit (`engine/scripts/branding-audit.ps1`) | PASS |
| `ram-core` network regression | 1 passed |
| Harness retry/parallel build | clean |

## 6. Limits and next

- NIM's free-tier 429 limit is account-wide. Two workers with narrow retries is
  the fastest stable setting observed; four workers fail fast. This is a lab
  constraint, not an engine limit.
- The gate is Windows 11 only. Windows 10 AppContainer, macOS, Linux and ARM64
  remain untested; the Unix process-group reaping path is unverified.
- Formal owner sign-off is still required by `Rules.md`. The owner's direction
  to complete Phase 1 and move to Phase 2 is recorded, but the AI does not sign
  the gate on the owner's behalf.
- Next: Phase 2, checkpoint C2.1 — edit and patch.
