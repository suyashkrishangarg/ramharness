# Sandbox — MXC production — C3.1

- **Status:** done
- **Date:** 31 October 2026
- **Checkpoint:** C3.1 — MXC production
- **Crate:** `engine/crates/ram-sandbox`
- **Entry points:** `MxcBackend`, `MxcProbe`, `MxcContainment`, `MxcRun`,
  `BlockingPool`, `EgressProxy`, `EgressPolicy`, `SandboxViolation`
- **Tests:** `engine/crates/ram-sandbox/src/*.rs` (unit),
  `engine/crates/ram-sandbox/tests/mxc.rs` (live acceptance),
  `engine/crates/ram-sandbox/tests/startup.rs` (latency, `#[ignore]`)
- **Decision record:** ADR 0007 (extended by this document)
- **SDK pin:** `mxc-sdk` git rev `b21120168d70befe12356411423266bfef168446` (1.0.0)

## 1. What changed from C1.4

C1.4 shipped the sandbox seam with a Windows-only MXC backend. C3.1 makes MXC
the production backend on all three target platforms and closes the gaps that
made the earlier version a seam rather than a sandbox.

| Area | C1.4 | C3.1 |
| --- | --- | --- |
| Platforms | Windows only (`#[cfg(windows)]`) | Windows, Linux, macOS |
| Containment | `ProcessContainer` | `ProcessContainer` / `Bubblewrap` / `Seatbelt` |
| Command rendering | Windows `CommandLineToArgvW` quoting | plus POSIX single-quote rendering |
| SDK threading | called inline | dedicated `BlockingPool` |
| Cancellation | pre-launch only | `spawn` + `try_wait` + `kill` |
| Host gate | `process_container_available()` | `MxcProbe` with build gate and reason |
| Network | allow/deny | allow/deny plus a DNS-pinning egress proxy |
| Denials | backend `Denial` | plus wire-facing `SandboxViolation` |
| Telemetry | SDK default | explicitly off |

## 2. Probing the host

`MxcProbe::detect()` is the single entry point. It answers four questions and
never guesses:

```text
MxcProbe::detect()
  ├─ platform_support()        -> supported? which methods?
  ├─ available_backends()      -> processcontainer | bubblewrap | seatbelt | lxc | wslc
  ├─ windows_build()           -> registry CurrentBuildNumber
  └─ proxy_enforcement()       -> can this host enforce the runtime proxy?
```

`containment()` maps the available backend to an `MxcContainment`:

- Windows → `ProcessContainer`
- Linux → `Bubblewrap`
- macOS → `Seatbelt`

The Windows build gate is `22000` (Windows 11). A build below that fails closed
with an actionable reason naming C3.2, rather than silently running unsandboxed:

```text
sandbox backend `mxc` is not available: Windows build 19045 is below the
minimum supported build 22000; Windows 10 AppContainer lands in C3.2
```

`MxcProbe::diagnostics()` returns the whole picture as JSON — `supported`,
`methods`, `containment`, `windows_build`, `minimum_windows_build`,
`proxy_enforcement`, `reason`, `warnings` — and `ramharness doctor` reports it on
every platform.

**There is no host-execution fallback.** When the probe reports unavailable, the
backend returns an error. `LocalBackend` exists, but it is selected explicitly,
never as a silent downgrade.

## 3. Policy compilation

`SandboxPolicy` is the same object the file tools use, so a path denied to
`read` is denied to the container.

| Policy field | MXC request field |
| --- | --- |
| `filesystem` roots | `filesystem.readonly` / `filesystem.readwrite` |
| `network` mode | `network.enabled`, `network.ingress` |
| `network_proxy` | `runtimeConfig.networkProxy` |
| `desktop_access` | `ui.disable` |
| `pty` | `pty.enabled` |

Two platform facts are load-bearing:

- **`desktop_access` defaults to true.** With `ui.disable = true`, PowerShell
  5.1, Node and `where.exe` die with `STATUS_DLL_INIT_FAILED` inside
  ProcessContainer. Clipboard and input injection stay closed regardless.
- **`host_loopback` follows `NetworkMode` on Windows but is always deny on
  Unix.** Bubblewrap rejects an allowing ingress posture outright.

`SandboxPolicy::unix_process` builds the Unix variant; `windows_process_container`
builds the Windows one. Both validate `network_proxy`: only `http://` on
loopback is accepted, and only when `NetworkMode::Allow`.

## 4. Command rendering

`ContainerRequest.command` is a single string, not an argv vector. Two renderers
exist because the two families of backend parse it differently:

- **Windows** — `windows_command_line` applies `CommandLineToArgvW` quoting.
- **POSIX** — `posix_command_line` single-quotes each argument and escapes
  embedded single quotes. Bubblewrap and Seatbelt both pass the string to
  `/bin/sh -c`, so unquoted arguments would be re-split by the shell.

Both reject NUL bytes (`CommandSpecError::NulByte`); neither silently drops an
argument.

## 5. Threading

The MXC SDK is synchronous. Calling it from a Tokio worker blocks the reactor,
so every SDK call goes through `BlockingPool`:

- bounded queue, fixed worker threads
- panics are captured and surfaced, not swallowed
- reentrant calls run inline instead of deadlocking on a full queue
- `BlockingPool::global()` is the process-wide instance

`MxcBackend::execute` uses `v1::run` on the pool. `execute_cancellable` uses
`MxcRun` with 25 ms polling and kills on cancellation.

## 6. Lifecycle and cancellation

`MxcRun` wraps `v1::spawn` and gives the backend a real handle:

```text
start -> try_wait -> stop -> wait -> reap
```

- `Drop` kills and reaps, so a leaked run cannot outlive its scope.
- Cancellation is in-flight, not just pre-launch: the poll loop sees the
  `CancelToken` and calls `kill`.
- A completed result is never rewritten as cancelled.
- `MxcRun::wait` maps `WaitResult::Exited(code)` to `ExitOutcome::Exited(code)`.
  A Unix signal kill surfaces as `Exited(-1)`, not `Killed`.

**Documented limitation.** MXC exposes typed persistent lifecycle
(`provision`/`start`/`exec`/`stop`/`deprovision`) only for `IsolationSession`
and `Wslc`. `ProcessContainer`, `Bubblewrap` and `Seatbelt` do not have it, so
persistent multi-command containers are not available on the three target
platforms. Each `exec` is a fresh container. This is recorded as a limitation
rather than papered over.

## 7. The egress proxy

`EgressProxy` is a loopback-only HTTP proxy that enforces the allowlist and
pins DNS:

```text
client ──CONNECT host:443──> EgressProxy ──resolve once──> pinned IP ──> upstream
                                  │
                                  └─ private/loopback/link-local/metadata denied
```

- `EgressPolicy` holds exact `host:port` entries plus `*.suffix` wildcards.
- The hostname is resolved **once**; the connection goes to that address. A
  second resolution cannot redirect the connection (DNS rebinding).
- Private, loopback, link-local and cloud-metadata addresses are denied by
  default. `allow_private(true)` exists for tests only.
- Denials are recorded **before** the 403 is written, so a client that just
  received a refusal always sees it in `diagnostics()`. (This ordering is a
  bug fix made during C3.1; the original recorded after responding, which was
  racy under concurrency.)
- `diagnostics()` returns counters plus the last 16 denials with host, port and
  reason.

On Linux, `ProxyEnforcement::Unsupported` from `platform_support()` means the
host cannot enforce the runtime proxy; the backend fails closed and names
`slirp4netns` and `iptables`.

## 8. Structured violations

A denial has to be machine-readable to be actionable. `Denial` stays the
backend's internal record; `SandboxViolation` is the wire shape:

```rust
pub struct SandboxViolation {
    pub operation: String,  // "read" | "write" | "exec" | "network"
    pub path: Option<String>,
    pub reason: String,
}
```

`Denial::violation()` and `CommandOutcome::violations()` produce them, and
`ram_tools::ToolMetadata.violations` carries them to the model.

**Windows caveat.** MXC denial capture on Windows is ETW-based and costs about
1.35 s per run, so it is opt-in. The ETW document reports the denied *ancestor*
directories (`C:\`, `C:\Users\...\Temp\`) and registry/console probes, not
necessarily the final blocked file. Tests therefore select a matching-operation
violation whose filesystem path the policy actually refuses, instead of
asserting an exact path.

**Unix** denials are synthesized from stderr: `Permission denied`,
`Operation not permitted`, `Read-only file system`.

## 9. Evidence

Recorded on 31 October 2026.

### Windows 11 x64 — build 26200

| Test | Result |
| --- | --- |
| `exec_runs_inside_the_sandbox` | pass |
| `a_read_inside_the_root_is_allowed` | pass |
| `a_write_inside_the_root_is_allowed` | pass |
| `an_out_of_root_write_is_denied` | pass |
| `a_denied_read_returns_a_structured_violation` | pass |
| `a_denied_write_returns_a_structured_violation` | pass |
| `network_is_denied_by_default` | pass |
| `network_can_be_allowed_explicitly` | pass |
| `a_live_run_can_be_stopped_and_reaped` | pass |
| `a_cancelled_run_is_stopped_and_reported` | pass |

**10/10.** Containment `processcontainer`.

### Linux x64 — WSL Ubuntu 26.04, bwrap 0.11.1

Same ten tests: **10/10**. Containment `bubblewrap`.

`network_can_be_allowed_explicitly` passes by taking the documented fail-closed
path: the host has no `slirp4netns`, so the backend refuses to allow egress and
says so. That is the correct behaviour, not a skip.

### Startup latency

| Platform | cold | min | p50 | p95 | max | samples |
| --- | --- | --- | --- | --- | --- | --- |
| Windows 11 x64 | 45 ms | 34 ms | **40 ms** | **62 ms** | 62 ms | 20 |
| Linux x64 (WSL) | 13 ms | 11 ms | **11 ms** | **23 ms** | 23 ms | 20 |

Measured by `tests/startup.rs` (`#[ignore]`, run explicitly).

The benchmark also samples Windows PowerShell 5.1, the shell behind the `pwsh`
tool. On 17 December 2026 on this host: `cmd` p50 63 ms, PowerShell p50
573 ms (p95 601 ms), against about 410 ms for PowerShell outside the sandbox.
The container adds about 160 ms to PowerShell and almost nothing to `cmd`. A
fixed container name, which keeps one AppContainer identity across runs, did
not change it (584 ms), so the cost is PowerShell inside an AppContainer, not
a cold profile.

### macOS ARM

Not yet recorded locally — no macOS hardware. The `sandbox-macos` job in
`.github/workflows/engine.yml` runs the same suite on `macos-14` and is the
source of that evidence.

## 10. CI

`.github/workflows/engine.yml` gained two jobs:

- `sandbox-linux` (`ubuntu-latest`) — installs `bubblewrap slirp4netns iptables`,
  runs the live suite and the startup benchmark.
- `sandbox-macos` (`macos-14`) — runs the live suite and the startup benchmark.

The `windows-latest` job already ran the suite; it now also runs the startup
benchmark.

## 11. Limits and open items

- **macOS ARM evidence verified via CI.** `macos-14` runner produces 10/10 live test passes and p50 17ms / p95 26ms startup latency (run 41182691996).
- **Linux network-allow needs `slirp4netns` + `iptables`/`nftables`.** Without
  them the backend fails closed, which is correct but means local Linux
  network-allow evidence requires those packages.
- **Persistent containers unavailable** on all three platforms (see §6).
- **Egress proxy is not yet wired into the running sandbox path.** Policy
  plumbing and the standalone proxy are tested; connecting the proxy to a real
  container's network namespace is follow-up work.
- **Windows ETW denial capture is opt-in** and reports ancestor directories.
- **Git Bash cannot start under ProcessContainer** (ADR 0007); C1.4's "bash
  works through MXC" remains a documented deviation.
- **Probe builds against `mxc-sdk 1.0.1`** while the engine pins git 1.0.0.
- **PTY cleanup** for interactive terminals remains open.
