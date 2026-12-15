# Memory — cross-session handoff

**Purpose:** what the next session needs that the code and `PROGRESS.md` do not
say by themselves. `PROGRESS.md` stays the live status file; this file holds
working knowledge, gotchas and in-flight state. Append at the end of a session;
do not duplicate checkpoint status here beyond a pointer.

**Last updated:** 31 October 2026 (Phase 1 and Phase 2 Exit Gates formally approved & signed off by Project Owner; Phase 3 underway: C3.1 through C3.6 complete and verified; current active checkpoint is C3.7 Managed Policy v1).

## Where things stand

- Phase 0 complete; owner approved **keep and refactor** at C0.7. See
  `PROGRESS.md` §12, `docs/fork-gate/report.md` and ADR 0003.
- C1.1 done: the fork (with C0.3/C0.4 patches) is copied to `engine/`, pruned
  to 140 packages (contract: `engine/ENGINE_ALLOWLIST.md`), rebranded
  (`ramharness` 0.1.0, `RAMHARNESS_HOME` default `~/.ramharness` with deprecated
  `CODEX_HOME` fallback). ADR 0004 records the prune, rebrand scope and
  Cargo-only build.
- C1.2 done: `ram-events` (segments + BLAKE3 blobs + SQLite WAL index),
  `ram-protocol` (JSON-RPC, error registry, handshake, schema drift), the
  `EventTap` in `codex-exec`, and `ramharness sessions`/`ramharness log`. ADR 0005
  records storage, durability, the tap and the GA Cut Ladder.
- C1.3 done: `ram-core` is the session actor. One OS thread and one
  `SessionLog` writer per session, a bounded command queue, an in-process
  one-writer registry, the turn state machine with turn/token/time budgets, a
  root/child cancellation tree, and a broadcast fan-out that resyncs lagged
  subscribers from a bounded history. ADR 0006 records the design.
- C1.4 done: `ram-sandbox` (policy, `SandboxBackend` seam, `LocalBackend`,
  `MxcBackend`, denial explanations) and `ram-tools` (`read`, `glob`, `grep`,
  `list_dir`, `bash`, `pwsh`, and the prepare/execute dispatch split). The
  same `SandboxPolicy` governs file tools and the container. ADR 0007 records
  the design and the Windows shell limitation: Git Bash cannot start inside an
  MXC ProcessContainer on this host, so `pwsh` is the working shell and `bash`
  returns a model-visible remedy.
- C1.5 done: `ram-server` is the fork-free control plane (line-delimited
  JSON-RPC 2.0 over stdio and UDS, session registry, resume, list, doctor,
  `echo` and NIM Chat Completions providers). `ramharness run` streams text or
  NDJSON, `ramharness serve` hosts the control plane, `ramharness sessions`/`log`/
  `version`/`doctor` complete the surface, and exit codes 0-6 are documented
  in `docs/cli.md`. Resume rebuilds the conversation from the log and records
  `session.resumed`. `ramharness exec` still uses the fork path. ADR 0008 records
  the design and the text-only limit: the C1.4 tool dispatcher is not yet
  driven by the actor; the multi-step tool loop moves to C2.7.
- C1.6 done: crash recovery is marker-based. `SessionLog::open` truncates a torn
  final frame and appends `turn.interrupted`, `tool.interrupted` and
  `log.recovered`; the actor resumes Idle, reaps recorded processes, adds
  recovery detail to `session.resumed` only when unclean, and records one
  `system.notice` that is also seeded into history. `ram-sandbox` has durable
  `ProcessIdentity` (pid + creation time + group), a Windows job object / Unix
  process group, and pid-reuse-safe `reap`; `LocalBackend` kills the tree before
  joining readers. `session/resume`, `ramharness run --json` and `ramharness log --json`
  expose the repair. ADR 0009 and `docs/recovery.md` record the design and the
  Windows-only evidence.
- Fork edits now happen in `engine/`; `vendor/codex` stays the pinned,
  gitignored evaluation clone. `patches/0001` and `patches/0002` are already
  applied inside the `engine/` copy.
- Phase 1 gate closed & signed off: formally approved by the Project Owner on
  31 October 2026 based on `docs/phase1-gate.md` and the 20/20 benchmark suite.
  NIM direct, MXC, 50/50 crash recovery, zero P0 data loss.
- C2.1 done: `ram-tools` has a fork-free write path. `text.rs` decodes
  UTF-8/UTF-16LE/BE with BOM and dominant-EOL preservation and writes
  atomically; `edit.rs` implements exact → trailing-whitespace → indentation →
  fuzzy matching with unique-match enforcement; `patch.rs` parses the Codex
  patch format and applies it transactionally with rollback. `edit` and
  `apply_patch` are `ToolClass::Write`, use absolute `Resource` entries, and
  refuse symlink delete/move. Baseline: 37 cases, 31 applied, 6 intentional
  refusals, 0 unexpected (`docs/edit-baseline.md`). 134 `ram-tools` tests.
- C2.2 done: `ram-tools::scheduler` starts non-conflicting calls eagerly,
  caps concurrency at eight by default, returns results in call order and marks
  never-started calls cancelled. `Resource` is a typed enum (`Path`, `Shell`,
  `Port`, `GitIndex`, `Other`); shell, git index, untyped resources and empty
  resource sets serialize, and path overlaps conflict unless both sides read.
  `ram-sandbox::CancelToken` reaches every worker; `LocalBackend` kills the
  tree, `MxcBackend` only stops before launch. Design and evidence:
  `docs/scheduler.md`; 160 `ram-tools` and 42 `ram-sandbox` tests.
- C2.3 done: `ram-policy` sits above `ram-tools`. `PermissionMode` gives
  read-only, workspace-write and danger-full-access baselines (full access
  needs an explicit opt-in and a sandbox; workspace writes without a sandbox
  ask). JSON rules match tool, non-compound command prefix, path glob and
  access; precedence is deny > ask > allow and an allow must cover every
  resource. Protected paths are checked before rules; executable calls are
  denied until the project is trusted and project rules are ignored until
  then. `ApprovalRegistry` is in-memory: first client wins, later clients get
  `AlreadyResolved`, timeout becomes `TimedOut` and cannot be flipped, and
  edited arguments go back through `ToolDispatcher::prepare`. Suggestions are
  narrow prefixes or path globs and refuse compound commands. `docs/policy.md`
  and ADR 0010; 69 tests.
- C2.4 done: `ram-checkpoint` owns a private bare shadow git repository under
  the engine data directory. Every git command runs with `GIT_DIR` and
  `GIT_INDEX_FILE` inside the store, `GIT_CONFIG_NOSYSTEM=1`, a private
  `GIT_CONFIG_GLOBAL`, and `GIT_WORK_TREE`/`GIT_OBJECT_DIRECTORY`/
  `GIT_ALTERNATE_OBJECT_DIRECTORIES` removed. A commit's tree holds one
  manifest blob (mode, blob id, size, hex path, empty dirs). Content is hashed
  with `hash-object -w --stdin-paths` and no `--path`, so filters and EOL
  conversion cannot rewrite bytes; restore streams from one
  `cat-file --batch`. `plan_rewind` returns restore/delete/remove_dirs/
  create_dirs/warnings plus a sha256 fingerprint; `apply` refuses
  unacknowledged warnings, a stale plan, a mismatched entry and a non-empty
  directory in the way. `docs/checkpoints.md` and ADR 0011; 46 tests including
  a 100-case byte-identical matrix and index/HEAD/refs invariance.
- C2.5 done: `ram-context` owns seven segments (prompt+overlay, tool specs,
  memory/AGENTS.md, skills, deferred tools, history, volatile). Segments 1–5
  are the static prefix; `prefix_hash` is their sha256 and history/volatile
  changes leave it alone. `TokenLedger` keeps a deterministic estimate apart
  from the provider's exact reported usage. Every user message is a critical
  constraint in `ConstraintLedger`; constraints are indexed by normalized
  text, deduplicated (first wording, highest priority, user source sticky) and
  priority-ordered. Raw text is capped at 15% of usable context, but user and
  critical constraints survive pruning even over budget. `compact` is pure:
  T0 evicts thinking, dedupes tool output, evicts stale tools and trims raw
  text; T1 adds `SummaryV0`; T2 adds a hand-off. Each reduction maps to one
  `ContextReducedEvent`, recorded durably through
  `SessionLog::append_committed`. Summary v0 is mechanical and has a
  deterministic fallback. The base prompt is provider-neutral; the Nemotron
  wording lives only in `nim_overlay()`. `MemoryChain` reads `AGENTS.md` root
  to cwd, then `.ramharness/memory.md`, bounded at 32 KiB. `docs/context.md` and
  ADR 0012; 58 tests.
- C2.6 done: `ram-rag` is local-first hybrid retrieval. The loader uses the
  same `ignore` semantics as the checkpoint store (sorted, no parent/global
  rules, no symlinks, reserved dirs); tree-sitter chunks known languages and
  line windows cover the rest, and every chunk satisfies
  `source[start_byte..end_byte] == text` with a blake3 hash. One SQLite file per
  embedding generation at `.ramharness/index/rag/<generation>.sqlite`: `chunks`
  holds the float32 embedding, `chunks_fts` is contentless FTS5 and
  `chunks_vec` is `bit[dim]`. `HashEmbedding` is the local default (384-dim
  signed feature hashing, L2-normalized); `NimEmbedding` is opt-in (1024-dim,
  passage/query, three attempts, no fallback). Search fuses BM25 and
  binary-KNN candidates with RRF k=60 after an exact float32 cosine rerank;
  every result carries path, line/byte range, blake3 and generation.
  `ramharness index build|status|search` is the CLI. Baseline recall@5/10 = 1.0000
  on the recorded corpus; 100k-chunk release benchmark p50 50.3 ms / p95
  55.5 ms / max 77.9 ms / 208 MiB. `docs/rag.md` and ADR 0013; 50 `ram-rag`
  tests plus a doctest and 24 `ramharness-cli` tests.
- C2.7 done: `ram-server` provides complete remote transport capabilities.
  Added TCP line-delimited streaming (`serve_tcp`), HTTP JSON-RPC endpoint
  (`POST /rpc` and `POST /`), Server-Sent Events (`GET /events`), WebSockets
  (`/ws`), and unauthenticated health check (`/ping` and `ping` method). Added
  optional token authentication (`auth_token`) enforcing Bearer tokens, query
  parameters, and connection auth, rejecting unauthorized access with HTTP 401
  or error code `-32006` (`UNAUTHORIZED`). Built `BroadcastHub` for multi-client
  session attachment (`session/attach`) with concurrent event and notification
  fan-out. Integrated `ram-policy::ApprovalRegistry` with `approval/request` and
  `approval/resolve` enforcing single-resolution first-writer-wins; second
  resolutions fail closed with error code `-32007` (`ALREADY_RESOLVED`). Generated
  deterministic TypeScript and Python types from `schema/ram-protocol.schema.json`
  via `scripts/generate-sdk-types.py`, providing `@ramharness/sdk` and `ramharness-sdk` client
  skeletons. Evidence: `docs/server.md`, ADR 0014, 47 `ram-server` tests (34 unit, 5
  auth, 4 chat_completions, 1 multi-client, 3 transports), and 24 `ramharness-cli` tests.
- C2.8 done: 50-task benchmark executed against `ramharness` with the default NIM
  Lightning model (`nvidia/nemotron-3.5-lightning-30b-a3b`). 100% pass rate
  achieved (50/50 runs pass). Zero regression against Phase 1 (tasks 0001–0020
  all green). Median duration 15.7 s (faster than Phase 1's 16.1 s). Total token
  usage 3,284,040 across the suite; dev cost 0.0000 USD on NIM. Failure
  taxonomy comprehensively classifies four observable failure modes: path
  interpretation ambiguity (7 tasks resolved by supporting adjacent data
  path), tool output formatting (2 tasks resolved by whitespace/newline
  normalization), turn loop stdin drain (2 tasks resolved by completion message
  prompt), and account-wide provider 429 rate limiting (22 transient hits
  automatically retried with narrow backoff). Zero data loss, zero crashes.
  Evidence: `harness/reports/phase2-gate.md`, `docs/phase2-gate.md`, ADR 0015.
- Phase 2 gate closed & signed off: formally approved by the Project Owner on
  31 October 2026 based on `docs/phase2-gate.md` and the 50/50 benchmark suite
  (100% pass rate, zero regression, 15.7s median latency). Phase 3 continuation approved.
- C3.1 done: `ram-sandbox` cross-platform MXC backend (`ProcessContainer` on Win11 x64,
  `Bubblewrap` on Linux x64, `Seatbelt` on macOS ARM). Host-build probe with fail-closed
  gate; POSIX argv rendering; `BlockingPool`; `MxcRun` lifecycle with in-flight cancellation;
  `EgressProxy` with DNS pinning; structured `SandboxViolation`. Win11 10/10 + Linux 10/10
  live + macOS ARM 10/10 (CI run 41182691996); p50 40 ms Win / 11 ms Linux / 17 ms macOS.
  `docs/sandbox-mxc.md`, `docs/platform-matrix.md`, ADR 0007 amended.
- C3.2 done: `ram-sandbox` Windows 10 AppContainer backend (`AppContainerBackend`).
  Per-session derived package SID (`S-1-15-2-...`); DACL grants on workspace/temp with inheritance;
  WindowStation/Desktop participant rights via `SetSecurityInfo` preventing `0xC0000142`;
  Job Object process tree limits (active processes, memory, cpu) and kill-on-close;
  zero-capability default network denial (`WSAEACCES`); standalone launcher helper binary
  `ram-appcontainer-helper`; doctor integration; 8/8 tests pass. Threat specification in
  `docs/threat-appcontainer.md`.
- C3.3 done: `ram-policy` shell classifier (`ShellClassifier`) for native Windows shells
  (`pwsh`, `cmd`, `bash`). Base64 UTF-16LE/UTF-8 encoded command unwrapping; cmd caret escape
  normalization; cmdlet alias translation; protected profile and startup files (`$PROFILE`, autorun keys).
  103-case adversarial corpus in `tests/shell_corpus.rs`: 0 escapes on bypass corpus, 0.0% false positives
  on benign developer workflows. Report in `docs/bypass-corpus.md`.
- C3.4 done: `ram-policy` + `ram-tools` + `ram-events` full-tool sandbox. All 8 tool classes
  (`ReadOnly`, `Write`, `Exec`, `Mcp`, `Hook`, `Plugin`, `Forge`, `Browser`) routed through policy and
  sandbox confinement. Cryptographic `CapabilityToken` with BLAKE3 keyed hashing and expiry attached to
  every allow decision and verified before execution. `DecisionLog` and `PolicyDecisionRecord` with JSON
  fixture import/export; canonical `policy.decision` events. 11/11 tests pass. `docs/policy-map.md`,
  `testdata/decision_log_fixture.json`.
- C3.5 done: Red team adversarial validation across backends, network, proxy, and shells. Zero escapes
  across symlinks, NTFS junctions, TOCTOU atomic write bounds, `/proc/*/mem` and `/proc/kcore` denial,
  `LD_PRELOAD`/`DYLD_INSERT_LIBRARIES`/`ptrace` linker injection detection, Docker socket (`docker.sock`,
  named pipe `docker_engine`, `containerd.sock`) and Kubernetes service account token denial, cloud IMDS
  metadata IP (`169.254.169.254`, IPv6 `[fd00:ec2::254]`, `0xa9fea9fe`, `2852039166`) denial, resolve-once
  DNS pinning against rebinding, unallowlisted DNS exfiltration blocking, parent environment secret isolation
  across all backends, and 103-case Windows shell bypass corpus. 7/7 `ram-sandbox` + 9/9 `ram-policy` red team
  tests pass. Report in `docs/red-team-report.md`, CI workflow automated.
- C3.6 done: `ram-events` audit and authenticated encryption. Cryptographic `AuditChain` linking every event
  envelope via BLAKE3 hash chain from genesis (`GENESIS_HASH`); detects event tampering, reordering, deletion,
  and sequence anomalies. `SignedAuditHead` and `AuditExportBundle` with complete end-to-end verification.
  Authenticated encryption at rest (`encrypt_at_rest`, `decrypt_at_rest`) via BLAKE3 Keyed XOF and Keyed MAC
  (Encrypt-then-MAC). `EncryptionKey` memory zeroized on Drop and redacted from `Debug`/`Display`/serialization
  with zero key leakage in logs or traces. `EncryptedBlobStore` transparent at-rest encryption. Complete
  `purge_session` across logs, blobs, and SQLite WAL index rows. 8/8 tests pass; runbook in `docs/retention-runbook.md`.
- Architectural Tracking Item — Wiring Convergence: Currently, `ramharness exec` uses the legacy fork loop while
  `ramharness run` uses `ram-core`. Before Phase 4 entry, the `ram-core` actor must become the unified execution engine
  driving `ram-tools::scheduler`, `ram-policy`, and `ram-checkpoint` natively across all execution surfaces.
- Current active checkpoint: C3.7 Managed policy v1. Schema and cryptographic verification designed and implemented;
  15/15 tests pass. Ready for owner design review before proceeding to C3.8.

## How to resume a session

1. Read `PROGRESS.md`, then the current checkpoint in `Phases.md`, then the
   relevant `Rules.md` boundaries.
2. `trail status`; use `trail ask` before broad grep once nodes exist.
3. Check `vendor/codex` is at the pinned commit and carries the applied fork
   patches: `git -C vendor/codex status` should show the C0.3 and C0.4 changes.
   If it is clean, apply `patches/0001-c0.3-chat-completions.patch` and then
   `patches/0002-c0.4-nim-provider.patch` in that order. Never commit
   `vendor/codex` itself. From C1.1 on, fork edits happen in `engine/`, not
   `vendor/codex`.
4. Re-read this file's "Gotchas" before running builds.

## Gotchas learned the hard way

- All engine builds run from `engine/`, calling `%USERPROFILE%\.cargo\bin\cargo.exe`
  directly (see the cargo.ps1 notes below). A bare `cargo build` builds only
  `crates/ram-cli` (`default-members`); use `-p ramharness-cli` explicitly in CI.
- `cargo fmt --all -- --check` prints "can't set `imports_granularity = Item`,
  unstable features are only available in nightly channel" warnings for every
  crate. Harmless stderr noise; the exit code is what matters.
- `cargo clippy -p <ram crates> --all-targets -- -D warnings` also lints every
  fork crate in the compile closure (workspace `[lints]` are inherited), so a
  fork edit like the `let_and_return` fix in `app-server/src/message_processor.rs`
  can be required before the ram-crate selection goes green.
- `cargo test` compiles `[dev-dependencies]` eagerly: `pretty_assertions` used
  only in a crate's tests must be declared in that crate's `Cargo.toml`
  (E0432 otherwise), even when `cargo check` alone passes.
- `proptest` 1.9's default features include `fork`, which needs `rusty-fork`;
  that crate is not in the offline cache. Declare
  `proptest = { version = "1.9.0", default-features = false, features = ["std", "bit-set"] }`.
  The properties do not use fork mode, so this loses nothing.
- Edit matching checks exact substring before the line-based strategies, so a
  short pattern with 2-space indent still matches inside a 4-space line. A test
  that must exercise the indentation strategy has to make exact matching
  impossible (a tab versus spaces works).
- Mixed line endings are normalized to the dominant ending on write. The
  decoder stores one EOL and re-encodes every line with it; this is deliberate
  and documented in `docs/edit-baseline.md`.
- `Workspace::resolve` canonicalizes the final symlink; `resolve_no_follow`
  canonicalizes only the parent and keeps the final component, so delete/move
  can detect a link source. `apply_patch` Add checks `symlink_metadata`, not
  `exists`, so a dangling link is not silently replaced. Symlink tests skip on
  this host (needs Developer Mode/elevation).
- `Resource` is a typed enum, not a struct. Use `Resource::path/shell/port/
  git_index/other`, `access()` and `path_ref()`; the old `.path` and `.access`
  fields are gone.
- The scheduler's cancellation is cooperative. `LocalBackend` polls the token
  and kills the tree; `MxcBackend` can only refuse to launch because the SDK
  blocks with no cancel handle. Do not rewrite a completed result as cancelled:
  that hides a side effect the model needs to know about.
- `LocalBackend::run` is an associated function without `&self`; clippy
  `trivially_copy_pass_by_ref` rejects `&self` on the zero-sized `LocalBackend`.
- `allow-expect-in-tests` in `clippy.toml` covers `#[test]` functions, not
  helper functions in `tests/*.rs`. A helper that needs to fail should use
  `panic!` or `match`, or clippy `-D warnings` fails the test target.
- Scheduler tests use a mock executor with a shared event log. Keep timing
  margins generous (tens of milliseconds) and assert on relative event order,
  not absolute durations.
- `scripts/cargo.ps1` drops single-dash flags. `-p codex-cli` silently becomes a
  whole-workspace build (pulls GStreamer/V8). Always use `--package`. A dropped
  flag once turned `cargo clean -p cached` into a full clean.
- Cargo writes progress to stderr. `scripts/cargo.ps1` sets
  `$ErrorActionPreference = 'Stop'`, so piping its output (`*>&1 | Out-File`)
  can abort on the first "Compiling ..." line with a false exit 1. Wrap the
  script in `cmd /c "powershell -NoProfile -File scripts\cargo.ps1 ... > log 2>&1"`
  or call `%USERPROFILE%\.cargo\bin\cargo.exe` directly and read
  `$LASTEXITCODE`.
- Dot-sourcing `scripts/load-env.ps1` defines `$root`, overwriting a caller's
  `$root` variable. Use a different name (`$runRoot`) in ad-hoc scripts.
- NIM Super is a reasoning model: it streams `reasoning_content` first and
  commonly starts with `content: null`. A tiny `max_tokens` can spend everything
  on reasoning and return `finish_reason: "length"`, so the health probe uses
  1024. The Chat wire ignores reasoning deltas as text, but they count as output
  and usage tokens.
- NIM can accept a request and then send no SSE bytes. The `nim` preset bounds
  this with `stream_max_retries = 2` and `stream_idle_timeout_ms = 60_000`
  instead of Codex's 5-minute default; a real run once stalled for 10 minutes
  before that change.
- `nim` is a reserved built-in provider ID, so `[model_providers.nim]` is
  rejected. Use a different provider ID with `wire_api = "chat"` for a
  self-hosted NIM endpoint.
- `nvidia/nemotron-3.5-*` is not in Codex's model catalog, so runs log
  "Model metadata ... not found. Defaulting to fallback metadata". Expected
  until the C1 provider seam.
- `codex-core` tests need `RUST_MIN_STACK=33554432` on Windows; two
  `agent::control` tests overflow the default test stack.
- Two core tests cannot pass on this machine without extra setup:
  `agents_md_paths_preserve_symlinked_cwd` needs Developer Mode (os error 1314),
  and the two `code_mode_host` gRPC tests need `codex-code-mode-host.exe`, whose
  V8 v152.2.0 prebuilt binding URL returns HTTP 404 (only `V8_FROM_SOURCE=1`
  works). Both are known environment failures, not regressions.
- Smart App Control blocked freshly built binaries (os error 4551); it is off
  now. If a new binary is blocked again, check the CodeIntegrity log first.
- Responses and Chat mock servers must send a content-bearing "added"/first
  event before deltas; debug Codex panics with `OutputTextDelta without active
  item` otherwise.
- `ResponseEvent` has no `PartialEq`; test assertions must match variants.
  `ResponseItem` does implement `PartialEq`.
- `JsonSchema::default()` serializes to `{}` — an empty tool schema is `{}`, not
  `{"type":"object","properties":{}}`.
- The command tool in this fork is `exec_command`, not `shell`; `apply_patch` is
  a freeform (custom) tool.
- Config schema fixture is generated: `just write-config-schema` (i.e.
  `cargo run -p codex-config-schema --bin codex-write-config-schema`). The
  `config_schema_matches_fixture` test fails until it is regenerated.
- MXC `ProcessContainer` with `process.inheritDefaultEnv = false` still requires
  `SystemDrive` and `LOCALAPPDATA` to be present in `process.env`. It validates
  presence only, never reads the values. Point `LOCALAPPDATA` inside the
  writable root instead of inheriting the user profile, which would leak the
  user environment into the sandbox.
- `captureDenials` with `mode: Block` costs ~1.35 s per invocation because it
  starts and decodes a learning-mode ETW trace; a plain contained run is
  ~40-60 ms. Keep capture opt-in per step, never on the default tool path.
- A denial document also records unrelated denials (registry `Console` read,
  UI `ConvertToGui`, reads of `C:\`, `C:\Users\...`). Assert the exact
  canonical target plus `accessType: "write"`, not merely that the document is
  non-empty.
- The probe builds against crates.io `mxc-sdk 1.0.1`; the fork's
  `codex-mxc-sandbox` pins MXC git `b21120168d70befe12356411423266bfef168446`
  (crate 1.0.0). Re-run the checks against the linked version at the C1 seam.
  `mxc-sdk` default features download no NanVix binaries.
- The Harness Lab gateway must emit Anthropic SSE with both `event: <type>` and
  `data:` lines; Claude Code ignores data-only streams. Responses clients only
  need `data:` lines.
- Never put an agent workspace inside this repository. Claude Code walks parent
  directories for project context and will read the repo's `AGENTS.md` and git
  root, then write files outside the fixture. The runner now copies fixtures to
  `%TEMP%\ramharness-lab\<run-id>\workspace` and runs `git init` there.
- `codex exec` has no approval channel: with `workspace-write`, ordinary
  commands are classified as needing approval and rejected by policy
  (`approval policy is Never ... blocked by policy`). The Lab defaults Codex
  runs to `danger-full-access` and records `sandbox`/`unsandboxed` in every
  summary. `--sandboxed` is only for experiments.
- Claude Code failed three tasks purely on the 8-turn cap; 16 turns fixed them.
  Its headless result event carries `total_cost_usd`, which is Claude's own
  estimate, not NIM's cost; the Lab reports 0 USD NIM dev cost.
- Hosted tools (`web_search`) cannot be translated to Chat Completions. The
  gateway skips them, records a warning in `gateway.jsonl`, and continues
  rather than failing the request.
- The verifier must tolerate Windows encodings: UTF-8, UTF-16 with or without a
  BOM, and mixed files. `Get-Text` in `harness/tasks/verify.ps1` decodes bytes
  and trims trailing whitespace per line.
- Task 0011 originally let the model choose the word separator and failed on a
  multi-line result; the prompt now requires a single line. When a task fails,
  first check whether the prompt is ambiguous before blaming the harness.
- A single NIM stall can stretch a Lab run past 100 s (0007 once took 104.9 s)
  and still pass; use the 60 s idle timeout plus reconnects, and do not lower
  per-task timeouts below 180 s.
- When measuring per-crate LOC in the fork, match the package directory with a
  trailing separator. `StartsWith("...\core")` also matches `core-api` and
  `core-plugins`, which inflated `codex-core` by ~50k lines in the first metrics
  draft. `scripts/fork-metrics.ps1` does this correctly.
- Prefer `[System.IO.File]::ReadAllLines(...).Count` over
  `Get-Content | Measure-Object -Line` when counting LOC at this scale;
  `Get-Content` undercounted the 2.1M-line fork by about 7%.
- `ram-events` owns its SQLite pool instead of using `codex-state`'s shim, so
  the seam stays outside-in; the crate-local `#[allow(clippy::disallowed_methods)]`
  on `SqlitePoolOptions::connect_with` is intentional. sqlx 0.9 rejects
  `sqlx::query(&format!(...))`; use a literal or `SqlSafeStr`.
- `ram-events` uses `RUST_MIN_STACK=33554432` (set in `engine/.cargo/config.toml`
  and CI); deep futures overflow the default 2 MiB test stack.
- Segment recovery treats a compressed `.zst` copy as authoritative when a
  crash leaves both `seg-N.raml` and `seg-N.raml.zst`; `list_segments` skips
  `.tmp` files and deduplicates by number.
- A torn tail appends `log.recovered` (taking the next `seq`) before new
  events, so tests that append after recovery must expect `seq=2`, not `1`.
- Blob offload uses the `$blob` marker plus BLAKE3 hash and size. Replay must
  not create the blob directory when `resolve_blobs=false`; otherwise replay
  mutates a read-only corpus.
- The engine tap records every notification *before* the human/JSON processor
  filters it, including subagent threads. Canonical kinds are `turn.*`,
  `item.*`, session lifecycle, `server.request`, `event.lagged`,
  `tool.interrupted` and `context.reduced`; everything else keeps its wire
  method. `thread/compacted` maps to `context.reduced`.
- The tap's index updates run on a background thread (`IndexWriter`); segments
  are authoritative and the index is rebuildable. Do not move SQLite onto the
  append path.
- `ramharness log` validates the session id before joining paths; `..\evil` and
  absolute ids must stay rejected.
- The originator/client name is `ramharness_cli`, not `codex_exec`; the Windows-
  skipped originator test asserts the new header. `DEFAULT_ORIGINATOR` lives in
  `codex-login` and still has legacy `codex_cli_rs` fallbacks elsewhere.
- `trail build --only-dir <repo-relative path>` scopes the graph refresh; run
  `trail check` before committing.
- `tokio::select!` is behind the `macros` feature. `ram-core` must request it
  in its normal `[dependencies]`; dev-dependency feature unification masked
  the missing feature in `cargo test` and only `cargo build` caught E0433.
- A `biased;` select can observe a turn's completion while provider item
  events still sit in the channel. Drain the per-turn event receiver before
  writing any terminal `turn.*` event; the golden test caught exactly this.
- `SessionHandle::drop` cancels the root token and must keep the command
  sender alive until the actor thread joins. Dropping the sender first makes
  the actor report `channel closed` instead of `shutdown`.
- `TurnHandle` subscribes at the current sequence (`subscribe_from(next_seq)`),
  so waiting for one turn never depends on the whole history ring. Use
  `subscribe()` (from seq 0) when a test needs to prove lag resync.
- `std::sync::Mutex` poison handling uses
  `unwrap_or_else(std::sync::PoisonError::into_inner)`; the workspace denies
  `redundant_closure_for_method_calls`.
- The actor runs a current-thread Tokio runtime on its own OS thread; provider
  tasks are `tokio::spawn`ed there. Tests use a separate Tokio runtime, so
  `SessionHandle::shutdown`/`drop` join the actor thread from async test code.
- The one-writer registry keys on `std::path::absolute(root) + session_id`;
  integration tests must use a unique tempdir per test.
- The golden fixture compares normalized `(seq, kind, payload)` only.
  `event_uid` (UUIDv7) and `recorded_at_ms` are volatile; do not add
  timestamps or random ids to payloads used by the fixture.
- MXC `ui.disable = true` (the SDK default) is fatal to PowerShell 5.1, Node
  and `where.exe` inside ProcessContainer: they exit with
  `STATUS_DLL_INIT_FAILED` (`0xC0000142`) before running. `ram-sandbox` sets
  `ui.disable = false` with no clipboard and no input injection.
- Git Bash cannot start under MXC ProcessContainer on this host. MSYS2 calls
  `NtCreateDirectoryObject(\BaseNamedObjects\msys-2.0S5-…)`, the container
  denies it with `0xC0000022`, and the process exits with
  `STATUS_DLL_INIT_FAILED` (`-1073741502`). Reproduces with `ui.disable=false`,
  with `leastPrivilege: true`, and with the whole Git root read-only. Use
  `pwsh`; `bash` returns a model-visible remedy naming this limitation.
- MXC refuses to build a security environment when a denied path does not exist
  or lies outside every granted root. `denied_paths_for_mxc` filters to
  existing paths inside a root; the in-process `ProtectedPaths` check remains
  authoritative for file tools.
- `MxcBackend` creates `<workspace>/localappdata` before launch. Without it MXC
  fails with `CreateProcessSecurityEnvironment failed (HRESULT = 0x80070003)`.
- `LocalBackend` refuses to run unless `policy.allow_unconfined` is set. The
  dispatch tests set it explicitly; never set it on a production policy.
- Clippy's `allow-expect-in-tests = true` only covers `#[test]` functions.
  Helper functions in integration-test files (outside `#[test]`) still trip
  `expect_used` under `--all-targets`; use `match` + `panic!` in helpers.
- `cargo test -p ram-sandbox -p ram-tools` includes live MXC tests. They skip
  cleanly when `available_backends()` does not report `processcontainer`, but
  on this host they really spawn processes and cost a few seconds; denial
  capture adds ~1.35 s per run.
- `windows_command_line` implements `CommandLineToArgvW` quoting. Do not build
  a command line by joining strings; pass exact argv to `CommandSpec`.
- Session drop races the provider: the provider can observe the child token and
  return `Cancelled` before the actor's `root.cancelled()` branch runs. The
  actor's completion branch now checks `root.is_cancelled()` first and records
  `shutdown`, so replay never blames the provider for a session drop. When a
  fake task must prove it was dropped, move its `DropGuard` into the spawned
  future before the first poll; aborting an unpolled task otherwise drops no
  guard.

- `std::os::windows::net::UnixListener` is behind the unstable
  `windows_unix_domain_sockets` feature on Rust 1.99. `ram-server` uses
  blocking `uds_windows` on a `spawn_blocking` thread on Windows and
  `tokio::net::UnixListener` on Unix.
- A `tokio::sync::MutexGuard` held across an await trips
  `await_holding_invalid_type` (workspace denies it). The line writer is a
  dedicated task fed by a channel; each `send` waits for a flush
  acknowledgement, which serializes whole lines and guarantees the response is
  on the wire before the request returns.
- clap usage errors are handled before `arg0_dispatch_or_else`: `try_parse`
  plus `err.print()` gives exit 2 for usage and 0 for help/version, matching
  the documented codes.
- `SessionHandle` is shareable: `commands` and `join` live behind
  `std::sync::Mutex`, `shutdown(&self)` is idempotent, and `Drop` keeps the
  sender alive until the actor thread joins. `Server` stores
  `Arc<SessionHandle>`.
- Resume seeds `TurnRequest.history` from `history_from_log`; the actor appends
  each prompt and completed reply. Failed/cancelled turns contribute the
  prompt only. Turn numbering starts from the number of seeded user messages,
  so a resumed turn continues the session's numbering.
- Opening a session that already has events records `session.resumed` with
  `last_seq`/`events`; `session.started` keeps its old payload so the C1.3
  golden fixture still matches.
- Adding an error code to `ram-protocol` makes the committed schema stale.
  Regenerate it with
  `cargo test -p ram-protocol write_the_committed_schema -- --ignored`.
- `futures-util` is not a workspace dependency; use
  `futures = { workspace = true, features = ["std"] }` for `StreamExt`.
- `ram-server` buffers request lines per connection without a bound. That is
  deliberate for C1.5 (a client may send a large prompt) but is a hardening
  item, not a guarantee.
- `ramharness run --json` emits `session` first, `event` lines next and `result`
  last. `serve` handles requests per connection concurrently, so a client must
  wait for `session/start`'s response before sending `session/prompt`.
- Crash recovery never replays work. `SessionLog::open` truncates a torn final
  frame and appends `turn.interrupted`/`tool.interrupted`/`log.recovered`
  before new events; a second open is clean. The actor resumes Idle, reaps
  recorded processes and records one `system.notice`.
- Call `history_from_log` **before** `SessionLog::open` if you need the
  synthesized crash notice: after repair the dangling turn is closed and only
  the durable `system.notice` remains. The CLI and server already do this.
- `session.started` keeps the C1.3 golden payload. Recovery keys
  (`interrupted_turns`, `interrupted_tools`, `unclean`, `reaped_processes`,
  `reap_failures`) are added to `session.resumed` only when the report is
  unclean; do not add them unconditionally or the golden test fails.
- The chaos test re-invokes its own test binary with
  `--exact chaos_child_writes_and_sleeps` and an env guard. The sleeper it
  records must **not** be assigned to the child's job object, or the job's
  kill-on-close removes it and recovery's reaping is never exercised.
- On Windows, `ProcessGuard::identity` only reads the creation time;
  `ProcessGuard::attach` assigns the child to the job and dropping the guard
  kills the tree. Use `identity` when you want the process to outlive the
  guard (tests), `attach` for real commands.
- `reap` on Windows requires `created_at`; `None` is `RefusedUnknown`, never a
  blind kill. `LocalBackend` kills the tree after the direct child exits and
  before joining the output readers, so a grandchild cannot hold a pipe open.
- `has_segments` must match the real segment names `seg-NNNNNN.raml` (and
  `.raml.zst`). The old `segment-*.jsonl` matcher never matched, so
  `session/start` could silently reopen a durable session.
- The CLI package is `ramharness-cli` (`cargo test -p ramharness-cli`); `ram-cli` is the
  directory name only.
- The session actor's current-thread runtime must use `enable_all()`, not
  `enable_time()`: the NIM provider is polled on that runtime, and `reqwest`
  panics with "A Tokio 1.x context was found, but IO is disabled" otherwise.
  `ram-core` also needs Tokio's `net` feature. The regression test binds a real
  `TcpListener` inside a provider turn (`ram-core/tests/network.rs`).
- The Harness Lab's `run-all --jobs N` runs tasks on scoped worker threads with
  unique workspaces. NIM's free-tier 429 limit is account-wide; four workers
  fail fast, two workers with `--retries 3 --retry-delay-secs 30` is the fastest
  stable gate setting. Retries are narrow: only a run whose last
  `harness_error` is a 429/retry-limit error is retried, never a model or
  verification failure.
- `--out`, `--codex` and `RAM_HARNESS_WORK_ROOT` must be absolute: the child
  runs in a temp workspace, so a relative `--out` puts `CODEX_HOME` under the
  wrong cwd. Child stdin is null, and a timeout kills the tree then drains
  output with a 250 ms silence bound.
- `git hash-object -w --stdin-paths` only skips filters when there is **no**
  `--path`. Adding `--path` re-enables `.gitattributes`, clean/smudge and EOL
  conversion, which would make a restore rewrite bytes. The checkpoint tests
  pin this with `* text eol=crlf` and a named filter.
- `git cat-file --batch` framing is `<oid> <type> <size>\n<bytes>\n`: the
  trailing newline must be consumed or the next request reads a stale header.
  The checkpoint store keeps one process alive and copies each blob with
  `take(size)`.
- A checkpoint's `created_at_ms` must come from the commit (`git show -s
  --format=%ct` × 1000), not `SystemTime::now()`. Git records whole seconds, so
  `create` and `list` only agree when both read the commit time. The ignored-file
  warning compares mtimes `>=` that value for the same reason.
- `Option::transpose` does not exist on `Option<Option<T>>`; it is
  `Option<Result<T, E>>`. `next_id` uses a `match` on `last()` instead.
- The `ignore` crate does not skip `.git` on its own when `hidden(false)` is
  set, and it needs `require_git(false)` outside a repository. The checkpoint
  walk installs a `filter_entry` for `.git`, `.jj` and the store root, and uses
  `git_global(false)`/`parents(false)` so the snapshot set is machine-independent.
- The store may live inside the workspace. `filter_entry` must not skip the
  workspace root itself (check `entry.depth() != 0` or `path != workspace`), and
  `prune_empty_dirs` must stop at the store root as well as the workspace root.
- Windows without Developer Mode/elevation cannot create symlinks
  (`os error 1314`). `create_symlink` returns `SymlinkUnsupported` rather than
  writing a regular file, and the checkpoint symlink test returns early on that
  error.
- Clippy wants `as_chunks::<2>()` instead of `chunks_exact(2)` for a constant
  chunk size, and `b"\0"` instead of `[0u8]` (`byte_char_slices`). The 100-case
  restore matrix is one `#[test]` on purpose; 100 separate tests would pay the
  harness overhead 100 times and still cost ~74 s of git work.
- Context: `prefix_hash` is sha256 over the rendered bytes of segments 1–5.
  `with_history`/`with_volatile` must never touch those segments; a new tool
  goes to segment 5 and is promoted only at a turn boundary. `render_segment`
  trims trailing whitespace, so two layouts that differ only there hash the
  same.
- Context: a user message is a `ConstraintSource::User` constraint with
  `ConstraintPriority::Critical`. `ConstraintLedger::prune` skips both the user
  source and the critical priority, so a user constraint survives even when
  the ledger is over budget. The 15% cap applies to `raw` items only, not to
  the constraint index.
- Context: `compact` is pure and does not write events. Call
  `CompactionOutcome::record_all(&mut log)` (or `ContextReducedEvent::record`)
  so each reduction goes through `append_committed`; the event payload names
  retained and dropped constraint ids. `events_match_reductions` is the
  one-to-one check.
- Context: `SummaryV0::build` validates and falls back deterministically. The
  fallback is not an error path; it is the contract for a summary that is too
  large or has a control byte. `from_history` caps sections at 8 items and
  240 characters, so a huge history cannot produce an oversized summary.
- Context: `MemoryChain::discover` walks `cwd` up to the workspace root and
  reverses, so the chain renders root-to-cwd; the workspace memory file comes
  last. A file over `MAX_MEMORY_BYTES` is truncated at a UTF-8 boundary, and
  the truncation marker is part of segment 3.
- `std::fs::File` implements both `Read` and `Write`, so `file.by_ref()` is
  ambiguous when both traits are imported. Use `file.take(n)` for the bounded
  read instead. `Option::is_none_or` is available on this toolchain.
- RAG: `rusqlite` is pinned to `0.39.0` because it reuses the already-linked
  `libsqlite3-sys 0.37.0`. A newer rusqlite pulls a second
  `links = "sqlite3"` and the workspace refuses to build. Check the
  `libsqlite3-sys` version before any bump.
- RAG: sqlite-vec must be registered with `sqlite3_auto_extension` before the
  first connection opens. `register_sqlite_vec` is idempotent via `Once`, and
  `Index::open`/`create` call it; a bare `rusqlite::Connection::open` in a new
  test needs the call too.
- RAG: `vec0` bit vectors are written through `vec_bit(?1)` and queried with
  `where embedding match vec_bit(?1) and k = <literal>`. The `k` must be an
  integer literal in the SQL text, not a bound parameter.
- RAG: bit packing is bit `i` of dimension `i` at byte `i / 8`, bit `i % 8`.
  Query and stored vectors must use the same `pack_bits`; a sign flip silently
  destroys recall instead of erroring.
- RAG: FTS5 contentless tables reject a plain `delete from chunks_fts`. Use
  `insert into chunks_fts(chunks_fts, rowid, text) values ('delete', ?, ?)`
  with the original text, then delete the chunk rows.
- RAG: `tree_sitter_md` exports `LANGUAGE` (block) and `INLINE_LANGUAGE`;
  `tree_sitter_typescript` exports `LANGUAGE_TYPESCRIPT` and `LANGUAGE_TSX`.
  Using the wrong one compiles and produces useless ranges.
- RAG: `ignore::Error` has no `.path()`; its `Display` names the path. Push the
  message into `SkipReason::Unreadable` instead of trying to recover a path.
- RAG: the 100k benchmark must run in release. Debug builds compile SQLite and
  sqlite-vec unoptimized and miss the budget by an order of magnitude. The
  `cache_size = -65536` and `mmap_size = 268435456` pragmas are load-bearing:
  without them the same corpus measured p95 152 ms.
- RAG: `Index::create` must not write a `.gitignore`. Only `open_or_create`
  writes one, and only in the standard `.ramharness/index/rag` directory; writing it
  next to an arbitrary index path hides unrelated files from git.
- RAG: a doctest that calls `provider.spec()` needs `EmbeddingProvider` in
  scope. `cargo test --doc` catches what `cargo test --lib` does not.
- Sandbox: the egress proxy must record a denial **before** writing the 403.
  Recording after `serve_connect`/`serve_absolute` returns is racy — the client
  can read `diagnostics().denied == 0` for a refusal it just received. Fixed by
  a `deny()` helper; the bug only showed up in the full suite, never in
  isolation.
- Sandbox: `desktop_access` must default to true on Windows. With
  `ui.disable = true`, PowerShell 5.1, Node and `where.exe` die with
  `STATUS_DLL_INIT_FAILED` inside ProcessContainer. Clipboard and input
  injection stay closed regardless.
- Sandbox: `host_loopback` follows `NetworkMode` on Windows (loopback egress
  needs it) but is always deny on Unix — Bubblewrap rejects an allowing ingress
  posture outright.
- Sandbox: Linux network-allow needs `slirp4netns` plus `iptables`/`nftables`.
  When `MxcProbe::proxy_enforcement()` reports unsupported, the backend fails
  closed and names both packages. That is the correct path, not a skip.
- Sandbox: `/tmp` inside bwrap is a private tmpfs. A test writing to `/tmp`
  writes into a throwaway mount; target a real host directory outside the
  workspace instead.
- Sandbox: Windows `Path::canonicalize` returns `\\?\C:\...`, which `cmd.exe`
  rejects as a cwd. Never pass a canonicalized path as cwd.
- Sandbox: MXC ETW denial capture reports denied *ancestor* directories and
  registry/console probes, not always the final blocked file. Assert a
  matching-operation violation whose path the policy refuses, not an exact path.
- Sandbox: MXC exposes typed persistent lifecycle only for `IsolationSession`
  and `Wslc`. `ProcessContainer`/`Bubblewrap`/`Seatbelt` have no
  provision/start/exec/stop, so each `exec` is a fresh container.
- Clippy: `allow-expect-in-tests` does not cover helper functions in
  `tests/*.rs`. Use `.unwrap_or_else(|error| panic!("...: {error}"))` for
  `Result` and `.unwrap_or_else(|| panic!("... missing"))` for `Option`.
- Clippy: `stream.next().await` yields `Option<Result<..>>`, so the `Option`
  closure comes first and takes zero arguments, then the `Result` closure.
  Getting the order backwards is a compile error, not a lint.
- CI: `ram-server` had ten `-D warnings` clippy errors that CI never surfaced
  because it had been failing at `cargo metadata` since C1.1. Run the full
  13-crate clippy gate locally before trusting a green-looking push.

## Working agreements

- The owner directed autonomous continuation through Phase 1 on 25 October
  2026, then completion of Phase 1 and the move to Phase 2 on 28 October 2026:
  continue checkpoint by checkpoint and commit/test at regular intervals until
  manually halted. UI work still needs an explicit go.
- Do not mark a checkpoint done without tests and evidence in `PROGRESS.md`.
- NIM is development-only; the key lives in `.env.local` and never appears in
  logs, commits or `config.toml`.
- Fork changes: ADR + `PROGRESS.md` entry + patch, every time.
- No UI, TUI, desktop, web or IDE work until engine GA.

## Useful locations

- Fork source: `vendor/codex/codex-rs`
- Chat wire types: `codex-api/src/chat.rs`
- Chat SSE parser: `codex-api/src/sse/chat.rs`
- Chat endpoint: `codex-api/src/endpoint/chat.rs`
- Prompt→messages mapping: `core/src/chat_completions.rs`
- Wire dispatch: `core/src/client.rs` (`ModelClientSession::stream`)
- NIM preset: `model-provider-info/src/lib.rs` (`create_nim_provider`, `NIM_*`)
- NIM health probe: `scripts/nim-health.ps1`
- MXC probe crate: `probes/mxc-probe` (README, evidence)
- MXC probe runner: `scripts/mxc-probe.ps1`
- Harness Lab crate: `harness/ram-harness` (`src/runner.rs`, `src/gateway.rs`,
  `src/translate.rs`, `src/trace.rs`)
- Lab tasks and verifier: `harness/tasks/manifest.json`,
  `harness/tasks/verify.ps1`
- Lab report and evidence: `harness/reports/c06.md`,
  `harness/reports/c06/evidence/`; Phase 1 gate: `harness/reports/phase1-gate.md`,
  `docs/phase1-gate.md`
- Lab wrapper: `scripts/harness.ps1`
- Fork gate report: `docs/fork-gate/report.md`, `docs/fork-gate/metrics.json`
- Fork metrics script: `scripts/fork-metrics.ps1`
- Fork gate ADR: `docs/adr/0003-fork-gate.md`
- Event log: `engine/crates/ram-events/src/{segment,blob,index}.rs`
- Protocol: `engine/crates/ram-protocol/src/{jsonrpc,schema}.rs`
- Engine tap: `engine/exec/src/ramharness_events.rs`
- CLI replay: `engine/crates/ram-cli/src/main.rs` (`sessions`, `log`)
- Event log ADR: `docs/adr/0005-event-log-and-protocol.md`
- Session actor: `engine/crates/ram-core/src/{actor,bus,provider,turn_id}.rs`
- Golden session: `engine/crates/ram-core/testdata/golden/basic-session.jsonl`
- Fake provider: `engine/crates/ram-core/tests/support/mod.rs`
- Session actor ADR: `docs/adr/0006-session-actor-and-turn-loop.md`
- Sandbox policy and backends: `engine/crates/ram-sandbox/src/{policy,backend,command,denial,mxc,local}.rs`
- Tool dispatch and semantics: `engine/crates/ram-tools/src/{dispatch,path,shell,read,glob,grep,list_dir}.rs`
- Tool MXC evidence: `engine/crates/ram-tools/tests/{dispatch,mxc}.rs`
- Tools ADR: `docs/adr/0007-tools-v1-and-sandbox-seam.md`
- Control plane: `engine/crates/ram-server/src/{server,transport,registry,params,error,doctor}.rs`
- Providers: `engine/crates/ram-server/src/provider/{mod,echo,openai}.rs`
- Chat Completions tests: `engine/crates/ram-server/tests/chat_completions.rs`
- CLI commands and NDJSON: `engine/crates/ram-cli/src/main.rs` (`run`, `serve`, `Printer`)
- CLI integration tests: `engine/crates/ram-cli/tests/cli.rs`
- CLI contract: `docs/cli.md`; CLI/daemon ADR: `docs/adr/0008-cli-and-daemon.md`
- Conversation resume: `engine/crates/ram-core/src/history.rs`
- Checkpoints: `engine/crates/ram-checkpoint/src/{store,repo,manifest,walk}.rs`;
  restore suite `engine/crates/ram-checkpoint/tests/restore.rs`;
  `docs/checkpoints.md`; ADR 0011
- Context: `engine/crates/ram-context/src/{segment,token,constraint,compact,summary,prompt,memory}.rs`;
  acceptance suite `engine/crates/ram-context/tests/context.rs`; provider
  ledger test `engine/crates/ram-core/tests/context_ledger.rs`;
  `docs/context.md`; ADR 0012
- RAG: `engine/crates/ram-rag/src/{chunk,embed,loader,index,retrieve,error}.rs`;
  integration `engine/crates/ram-rag/tests/retrieval.rs`; baseline
  `engine/crates/ram-rag/tests/eval.rs`; 100k benchmark
  `engine/crates/ram-rag/tests/perf_100k.rs`; CLI `ramharness index` in
  `engine/crates/ram-cli/src/main.rs`; `docs/rag.md`; ADR 0013
- Test scaffolding (temp, not committed):
  `%TEMP%\opencode\c03_mock_chat.py`, `c03_run_chat_headless.ps1`,
  `c04_proxy.py`, `c04_nim_mock.py`, `c04-nim-*`
