# Engine allowlist

This file is the workspace allowlist contract for `engine/`. After ADR 0051
removed `codex-exec` and `codex-utils-cli` from `ram-cli`, **87 unreachable fork
packages** were pruned on 20 December 2026.

## Build entry points

- `default-members = ["crates/ram-cli"]` — a bare `cargo build` in `engine/`
  builds the `ramharness` binary and its dependency closure.
- CI (`.github/workflows/engine.yml`) tests and clippy-checks all **16**
  `ram-*` crates (`ram-agent`, `ram-checkpoint`, `ram-cli`, `ram-computer`,
  `ram-context`, `ram-core`, `ram-events`, `ram-mcp`, `ram-policy`,
  `ram-protocol`, `ram-rag`, `ram-runtime`, `ram-sandbox`, `ram-seams`,
  `ram-server`, `ram-tools`).

## Kept (64 workspace packages)

- **16 `ram-*` crates** (the engine itself). Across all 16 crates, only
  `ram-cli` depends on any fork crate (`codex-arg0` for self-reentry helpers and
  `codex-utils-home-dir`).
- **44 fork runtime/build packages** in the normal/build closure of `codex-arg0`
  and `codex-utils-home-dir` (`apply-patch`, `arg0`, `async-utils`, `build-info`,
  `codex-api`, `codex-client`, `config`, `core-plugin-common`, `execpolicy`,
  `exec-server`, `exec-server-protocol`, `ext/items`, `features`, `file-system`,
  `file-watcher`, `git-utils`, `http-client`, `install-context`, `linux-sandbox`,
  `model-provider-info`, `mxc-sandbox`, `network-proxy`, `otel`,
  `process-hardening`, `protocol`, `sandboxing`, `shell-command`, `skills`,
  `uds`, `utils/*`, `websocket-auth`, `websocket-client`, `windows-sandbox-rs`).
- **4 fork test-support packages** referenced by kept fork crates'
  `[dev-dependencies]` (`utils/cargo-bin`, `exec-server/tests/support`,
  `test-binary-support`, `windows-sandbox-rs/tests/support`).

## Pruned

- **C1.1 (24 Oct 2026):** 33 TUI/cloud/V8/unused upstream packages.
- **20 Dec 2026:** 87 unreachable fork packages (including `core`, `exec`,
  `app-server*`, `chatgpt`, `analytics`, `cloud-config`, `code-mode*`, `ext/*`
  other than `ext/items`, `memories/*`, `rmcp-client`, `codex-mcp`, etc.).
  Also removed `codex-core` from `linux-sandbox/Cargo.toml` dev-dependencies
  and its two `codex-core`-dependent test files.

To inspect the current set:

```powershell
cd engine
cargo metadata --no-deps --offline --format-version 1 |
  ConvertFrom-Json |
  ForEach-Object { $_.packages } |
  ForEach-Object { $_.name } |
  Sort-Object
```

## Removed build systems

The upstream Bazel/Nix build (`BUILD.bazel` files, `*.bzl`, `MODULE.bazel*`,
`.bazel*`, `bazel/`, `default.nix`) is not carried; the engine builds with Cargo
and GitHub Actions.

## Changing the allowlist

Adding a workspace member means updating this file in the same change and
explaining why the engine needs it. Removing one means checking the CI build
selectors here and in `.github/workflows/engine.yml`.
