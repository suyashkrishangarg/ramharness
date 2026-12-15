# Engine allowlist

C1.1 copies the pinned Codex workspace into `engine/` and prunes it to what the
headless engine builds and runs. This file is the allowlist contract: a crate
belongs to the engine only if it is listed here or reachable from the engine
binary through normal or dev dependencies.

## Build entry points

- `default-members = ["crates/ram-cli"]` — a bare `cargo build` in `engine/`
  builds the `ramharness` binary and its dependency closure.
- CI builds `-p ramharness-cli` and tests the `ram-*` crates.

## Kept

148 workspace packages: the 13 ramharness crates plus 135 fork crates in the
dependency closure of `codex-exec`. The ramharness crates are `ram-cli`,
`ram-checkpoint`, `ram-context`, `ram-core`, `ram-events`, `ram-policy`,
`ram-protocol`, `ram-rag`, `ram-runtime`, `ram-sandbox`, `ram-seams`,
`ram-server` and `ram-tools`.
To list them:

```powershell
cd engine
cargo metadata --no-deps --offline --format-version 1 |
  ConvertFrom-Json |
  ForEach-Object { $_.packages } |
  ForEach-Object { $_.name } |
  Sort-Object
```

The kept fork crates fall into these groups:

| Group | Examples |
| --- | --- |
| Session and turn loop | `codex-core`, `codex-protocol`, `codex-prompts`, `codex-state` |
| Model and wire | `codex-api`, `codex-model-provider-info`, `codex-client`, `codex-login` |
| Sandbox and policy | `codex-sandboxing`, `codex-mxc-sandbox`, `codex-windows-sandbox`, `codex-linux-sandbox`, `codex-execpolicy` |
| Process and tools | `codex-exec-server`, `codex-shell-command`, `codex-tools`, `codex-apply-patch` |
| MCP and extensions | `codex-rmcp-client`, `codex-mcp`, `codex-extension-api`, `ext/*` |
| History and storage | `codex-rollout`, `codex-thread-store`, `codex-state` |
| Utilities | `codex-utils-*`, `codex-http-client`, `codex-otel` |

## Pruned

33 workspace packages were deleted from the copy. None is reachable from
`codex-exec`.

| Crate | Directory | Reason |
| --- | --- | --- |
| `codex-tui` | `tui` | Interactive UI; no UI before GA |
| `codex-cli` | `cli` | Interactive CLI; replaced by `crates/ram-cli` |
| `codex-cloud-tasks` | `cloud-tasks` | Cloud product surface |
| `codex-cloud-tasks-client` | `cloud-tasks-client` | Cloud product surface |
| `codex-cloud-tasks-mock-client` | `cloud-tasks-mock-client` | Cloud test double |
| `codex-cloud-client` | `cloud-client` | Cloud product surface |
| `codex-app-server-test-client` | `app-server-test-client` | Test client for the deferred server |
| `codex-code-mode-host` | `code-mode-host` | V8 host; prebuilt binding fails on this host |
| `codex-code-mode-runtime` | `code-mode-runtime` | V8 runtime |
| `codex-v8-poc` | `v8-poc` | V8 proof of concept |
| `codex-voice-host` | `voice-host` | Voice product surface |
| `codex-realtime-webrtc` | `realtime-webrtc` | Realtime product surface |
| `codex-guardian-v3` | `ext/guardian-v3` | Guardian v3 extension |
| `codex-bwrap` | `bwrap` | Linux bwrap helper for the pruned interactive path |
| `codex-windows-sandbox-service` | `windows-sandbox-service` | Windows sandbox service binary |
| `codex-responses-api-proxy` | `responses-api-proxy` | Debug proxy |
| `codex-thread-manager-sample` | `thread-manager-sample` | Sample crate |
| `codex-runtime-agent-instance` | `runtime-agent-instance` | Unused runtime shim |
| `codex-stdio-to-uds` | `stdio-to-uds` | Bridge utility for the deferred server |
| `codex-tcp-tunnel` | `tcp-tunnel` | Bridge utility for the deferred server |
| `codex-otel-trace-websocket` | `otel-trace-websocket` | Telemetry transport |
| `codex-config-schema` | `config-schema` | Schema generator for the deferred TUI |
| `codex-core-api` | `core-api` | Unused core shim |
| `codex-direct-tool-timing` | `direct-tool-timing` | Timing helper for the pruned path |
| `codex-mermaid` | `mermaid` | TUI diagram rendering |
| `codex-message-history` | `message-history` | TUI history view |
| `codex-ansi-escape` | `ansi-escape` | TUI text handling |
| `codex-utils-approval-presets` | `utils/approval-presets` | TUI approval presets |
| `codex-utils-critical-path` | `utils/critical-path` | Unused helper |
| `codex-utils-elapsed` | `utils/elapsed` | Unused helper |
| `codex-utils-fuzzy-match` | `utils/fuzzy-match` | TUI fuzzy matching |
| `codex-utils-readiness` | `utils/readiness` | Unused helper |
| `codex-utils-sleep-inhibitor` | `utils/sleep-inhibitor` | Desktop sleep control |

Their workspace member entries and `[workspace.dependencies]` entries were
removed, and the TUI-only `crossterm`, `ratatui`, `ratatui-macros` and `syntect`
workspace dependencies and the `crossterm` fork patch were dropped.

## Removed build systems

The upstream Bazel/Nix build (`BUILD.bazel` files, `*.bzl`, `MODULE.bazel*`,
`.bazel*`, `bazel/`, `default.nix`) is not carried; the engine builds with Cargo
and GitHub Actions. The upstream `docs/bazel.md` and `docs/protocol_v1.md`
reference pages are removed too; the fork's own docs remain in the pinned
evaluation clone.

## Deferred, still compiled

Crates that `codex-core` links directly cannot be removed without seam work.
They remain compiled and are tracked to C1.4 and Phase 2:

- `codex-guardian-reviewer` and `codex-guardian-v2` (guardian review),
- `codex-core-plugins` (marketplace and remote bundle installation),
- `codex-chatgpt`, `codex-backend-client`, `codex-analytics`, `codex-otel`
  (account, backend and telemetry paths),
- `codex-app-server` and `codex-app-server-transport` (protocol server, C2.8).

## Changing the allowlist

Adding a workspace member means updating this file in the same change and
explaining why the engine needs it. Removing one means checking the CI build
selectors here and in `.github/workflows/engine.yml`.
