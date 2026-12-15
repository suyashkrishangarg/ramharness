# ADR 0004 — The pruned, rebranded engine workspace

- **Status:** accepted
- **Date:** 24 October 2026
- **Checkpoint:** C1.1
- **Signed off by:** suyashkrishangarg, 24 October 2026
- **Base:** Codex CLI `f970f4be6783428af0d39527102917a5305c71d7`
- **Allowlist contract:** `engine/ENGINE_ALLOWLIST.md`

## Context

C1.1 turns the pinned fork into the ramharness workspace under `engine/`.
The fork is 168 workspace packages of mixed engine and product code
(TUI, cloud tasks, voice, realtime, V8 code mode, marketplace). ADR 0003
condition 1 requires an engine allowlist and a prune of the product surface
before rebranding. Upstream is not tracked; `vendor/codex` remains the pinned,
gitignored evaluation clone and all fork edits now happen in `engine/`.

## Decision

### Prune

The prune is the dependency closure of `codex-exec`, not a guess: 135 of the
168 fork packages are reachable from `codex-exec`, and 33 product packages
are deleted outright. `engine/ENGINE_ALLOWLIST.md` is the 140-keep / 33-prune
contract (5 ramharness crates + 135 fork crates); adding a workspace member means
updating that file.

Crates that `codex-core` links directly (guardian, marketplace, ChatGPT/
backend auth, analytics, otel, app-server) stay compiled; deleting them is
seam work tracked to C1.4 and Phase 2.

### Build system

The engine is Cargo-only. The upstream Bazel and Nix build files
(138 files: `BUILD.bazel`, `*.bzl`, `MODULE.bazel*`, `.bazel*`, `bazel/`,
`default.nix`), `docs/bazel.md` and `docs/protocol_v1.md` are removed from the
engine copy. The engine builds with `cargo` and GitHub Actions
(`.github/workflows/engine.yml`, windows-latest, Rust 1.99.1, `--locked`).

### Rebrand

User-facing only, at the C1.1 scope:

- Binary: `ramharness` (`crates/ram-cli`, package `ramharness-cli`), wrapping
  `codex_exec::run_main` via the fork's `arg0_dispatch_or_else` pattern. The
  fork's `codex-exec` bin stays as a dev artifact.
- Config home: `RAMHARNESS_HOME` primary, deprecated `CODEX_HOME` fallback; when
  both are set, `RAMHARNESS_HOME` wins; default `~/.ramharness`. Env resolution and its
  tests are rewritten in `utils/home-dir`.
- Identity: `DEFAULT_ORIGINATOR = "ramharness_cli"`; user-agent assertions updated.
- Help/usage/config strings: `ramharness`, `ramharness exec`.
- Workspace version `0.0.0` → `0.1.0`.
- Internal `codex_*` identifiers are not renamed yet; they are replaced by
  seam work in later checkpoints. `engine/scripts/branding-audit.ps1` audits
  the user-facing surfaces (`--version`, `--help`, `exec --help`, `doctor`)
  and reports residual tokens in the source files that own those strings.

### What CI builds

`default-members = ["crates/ram-cli"]`, so a bare `cargo build` in `engine/`
builds the engine binary and its closure. CI builds `-p ramharness-cli`, tests and
clippies the `ram-*` crates, and runs the branding audit.

## Consequences

Positive:

- The engine workspace is ~140 packages with one build system and one
  binary entry point; product surface cannot creep back in without a doc
  change.
- Branding decisions (env precedence, originator, help text) are pinned and
  tested before any seam work.

Negative:

- `codex-core`-linked product surface (guardian, marketplace, backend)
  remains compiled until C1.4/Phase 2, so the engine is bigger than final.
- Two names for the same code (`ram-*` and `codex_*`) until the seam
  checkpoints finish.

## Alternatives considered

- **Prune by opinion, not closure.** Rejected: anything not reachable from
  `codex-exec` either breaks the build or has no justification to stay.
- **Rebrand internal identifiers now.** Rejected: it would conflict with the
  seam work in C1.2–C1.5 and touch thousands of lines for no behavior change.
- **Keep Bazel/Nix.** Rejected: the engine targets Cargo + GitHub Actions on
  Windows; upstream build files would immediately rot.

## References

- `engine/ENGINE_ALLOWLIST.md`
- `docs/adr/0003-fork-gate.md`
- `engine/README.md`
- `.github/workflows/engine.yml`
